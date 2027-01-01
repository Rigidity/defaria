//! Heightmap terrain from Perlin noise, in chunks, for the planet the
//! world is on (`planets/` in a mod, [`Planet`]).
//!
//! Each column's height comes from noise mapped through splines, with
//! plains, mountains, ridges and valleys (see [`shape`]). Below the surface
//! is rock, then a few layers of soil, then the top, except high up and on
//! cliffs, which are bare rock. Here and there the cover (a tuft of grass)
//! grows on the top, and trees grow on it, in forests and alone (see
//! [`trees`]), and structures stand on it (see [`structures`]). Veins of
//! ore lie in the rock under it (see [`veins`]). Hollows below the sea level fill with the sea's fluid, and
//! the ground at and under the sea's edge is the shore. It goes on forever
//! in every direction, up and down too: rock all the way down, air all the
//! way up. `streaming` runs it, generating each chunk the first time it
//! loads ([`Terrain::chunk`]).
//!
//! What the planet says is data; how it's put together (which noise feeds
//! which curve, and the rules above) is this module's.

use bevy::prelude::*;

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use bevy::platform::collections::HashMap;
use defaria_core::{
    content::{
        self, Biomes, BlockState, Cover, CoverKind, FULL_FLUID, Features, Planet, Sea, Shape,
    },
    perlin::splitmix64,
    world::{CHUNK_SIZE, Chunk, ChunkCoord, VoxelFluid},
};

mod biome;
mod caves;
mod density;
mod far;
mod galleries;
mod geology;
pub mod pools;
#[cfg(test)]
mod regions;
pub mod rocks;
mod shape;
mod spline;
pub mod structures;
pub mod trees;
pub mod veins;

use biome::Climate;
use caves::{Carver, CaveNoise};
use density::{Band, Density, Lattice};
use pools::{PlacedPool, Ponds};
use rocks::{Outcrops, PlacedRock};
use shape::{NEIGHBOURS, Sample, TerrainShape};
use structures::{Placed, Settlements};
use trees::{Forests, Part, Tree};
use veins::{Lodes, PlacedVein};

/// The world's seed, which the terrain is generated from. Read once at
/// startup. A saved world keeps its own (see `save`).
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct TerrainSettings {
    pub seed: u64,
}

impl Default for TerrainSettings {
    fn default() -> Self {
        Self { seed: 0x0DEF_A41A }
    }
}

/// The blocks the terrain is made of: the planet's ground, sea and cover,
/// and its trees'.
#[derive(Debug, Clone)]
struct TerrainBlocks {
    /// The planet's ground: its rock is every biome's.
    ground: content::Ground,
    /// Each biome's ground, by its index (the planet's alone without
    /// biomes).
    grounds: Vec<content::Ground>,
    /// The most blocks of soil any of them has under its top.
    deepest: i32,
    sea: Sea,
    /// The planet's covers, then its biomes', in order, each with what's
    /// mixed into the seed for its own roll.
    covers: Vec<(Cover, u64)>,
    cover_states: std::collections::HashSet<BlockState>,
    /// The tree features the planet's and its biomes'
    /// trees grow, in order: the planet's `grow`, then each biome's.
    trees: Vec<content::Tree>,
}

impl TerrainBlocks {
    fn new(
        planet: &Planet,
        biomes: Option<&Biomes>,
        features: &[&Features],
        generator: u32,
    ) -> Self {
        let grow = features
            .iter()
            .flat_map(|features| &features.trees)
            .flat_map(|trees| &trees.grow);
        let grounds: Vec<content::Ground> = biomes.map_or(vec![planet.ground], |biomes| {
            biomes.list.iter().map(|biome| biome.ground).collect()
        });
        Self {
            ground: planet.ground,
            deepest: grounds.iter().map(|g| g.depth).max().unwrap_or(0),
            grounds,
            sea: planet.sea,
            cover_states: features
                .iter()
                .flat_map(|f| &f.covers)
                .filter(|c| c.since_generator <= generator)
                .flat_map(|c| &c.blocks)
                .copied()
                .chain(
                    planet
                        .cave_cover
                        .into_iter()
                        .flat_map(|cover| cover.floor.into_iter().chain(cover.ceiling)),
                )
                .flat_map(|state| {
                    std::iter::once(state).chain(planet.strata.iter().flat_map(move |s| {
                        s.materials
                            .iter()
                            .map(move |(_, table)| table[state.0 as usize])
                    }))
                })
                .collect(),
            covers: (features.iter())
                .flat_map(|features| {
                    features
                        .covers
                        .iter()
                        .filter(|c| c.since_generator <= generator)
                        .enumerate()
                })
                .map(|(nth, cover)| {
                    let salt = salt(cover.biome, COVER_SALT) ^ nth_cover_salt(nth);
                    (cover.clone(), salt)
                })
                .collect(),
            trees: grow.map(|grow| grow.tree.clone()).collect(),
        }
    }

    /// The ground of biome `biome`.
    fn ground_of(&self, biome: u8) -> &content::Ground {
        &self.grounds[biome as usize]
    }

    /// The block of a tree's part.
    fn tree_part(&self, kind: usize, part: Part) -> BlockState {
        part.state(&self.trees[kind])
    }

    /// Whether `state` is any of the covers.
    fn is_cover(&self, state: BlockState) -> bool {
        self.cover_states.contains(&state)
    }

    /// Whether `state` is any tree's log.
    fn is_log(&self, state: BlockState) -> bool {
        self.trees.iter().any(|tree| tree.logs.contains(&state))
    }

    /// Whether `state` is any tree's leaves.
    fn is_leaves(&self, state: BlockState) -> bool {
        (self.trees.iter()).any(|tree| tree.leaf_states.contains(&state))
    }

    /// Which block wins where trees and the ground meet: a tree's part goes
    /// where it ranks higher than what's there. Leaves fill only air and
    /// the cover, trunks go through leaves too, and nothing goes into the
    /// ground or the sea. Between two trees' parts of the same rank, the
    /// first tree's stays.
    fn rank(&self, state: BlockState) -> u8 {
        if state.is_air() || self.is_cover(state) {
            0
        } else if self.is_leaves(state) {
            1
        } else if self.is_log(state) {
            2
        } else {
            3
        }
    }

    /// The block of tree `kind`'s `part`, if it goes where `there` is (see
    /// [`Self::rank`]).
    fn planted(&self, kind: usize, part: Part, there: BlockState) -> Option<BlockState> {
        let state = self.tree_part(kind, part);
        (self.rank(state) > self.rank(there)).then_some(state)
    }
}

/// Answers "what voxel is at this world position?" for the whole world.
/// Shared with the tasks that generate chunks.
pub struct Terrain {
    seed: u64,
    blocks: TerrainBlocks,
    density: Density,
    strata: Option<geology::Geology>,
    bed_patches: Option<(
        content::schema::BedPatchesDef<BlockState>,
        defaria_core::perlin::Perlin,
    )>,
    /// The caves, if the planet has them.
    carver: Option<Carver>,
    galleries: Option<galleries::Network>,
    /// Ground whose top is at this height or higher is bare rock.
    rock_line: i32,
    /// The biomes of a `masses` planet in its climate, if it has them. A
    /// `land` planet's shape picks its columns' biomes itself.
    climate: Option<Climate>,
    /// The planet's forests, then its biomes', each with the biome it's
    /// in (none for the planet's) and its first tree's kind.
    forests: Vec<(Forests, Option<u8>, usize)>,
    cave_cover: Option<(content::CaveCover, defaria_core::perlin::Perlin)>,
    sites: Vec<Placed>,
    settlements: Vec<Settlements>,
    pub(crate) start: std::sync::OnceLock<crate::spawn::Start>,
    lodes: Lodes,
    ponds: Ponds,
    outcrops: Outcrops,
    /// Chunk columns' ground, worked out lately.
    grounds: Cache<Ground>,
    /// Chunk columns' plans, worked out lately.
    plans: Cache<Plan>,
}

/// Mixed into the seed for each biome's cover, so each rolls its own
/// chance.
const COVER_SALT: u64 = 0xC0BE_7A11_5A17_0001;
/// And for each after the first of a planet's or a biome's covers.
const NTH_COVER_SALT: u64 = 0xC0BE_7A11_5A17_0003;
/// How many blocks under the sea a column and those next to it are for
/// its caves under the sea's level to be carved, flooded.
const FLOODED_UNDER: i32 = 3;

impl Terrain {
    /// The terrain of `planet` from `seed`.
    pub fn new(seed: u64, planet: &Planet) -> Self {
        Self::for_generator(seed, planet, defaria_core::save::GENERATOR)
    }

    pub(crate) fn for_generator(seed: u64, planet: &Planet, generator: u32) -> Self {
        let galleries = planet
            .galleries
            .as_ref()
            .filter(|_| generator >= 9)
            .map(|g| galleries::Network::new(seed, g, planet.sea.level));
        let carver = (planet.shape.land())
            .filter(|_| galleries.is_none())
            .and_then(|land| land.caves)
            .map(|caves| Carver::new(seed, caves));
        let biomes = planet.biomes.as_ref();
        let climate = || biomes.map(|biomes| Climate::new(seed, biomes));
        // The planet's features everywhere, then each biome's in it.
        let planet_features = Features {
            covers: planet.covers.clone(),
            trees: planet.trees.clone(),
            structures: planet.structures.clone(),
            veins: planet.veins.clone(),
            pools: planet.pools.clone(),
            rocks: planet.rocks.clone(),
        };
        let mut features = vec![&planet_features];
        features.extend(biomes.iter().flat_map(|b| &b.list).map(|b| &b.features));
        let (density, rock_line) = match &planet.shape {
            Shape::Land(land) => {
                let shape = TerrainShape::new(seed, land, climate());
                let rock_line = shape.rock_line();
                (Density::land(seed, shape, land.overhangs), rock_line)
            }
            Shape::Masses(masses) => (Density::masses(seed, masses), i32::MAX),
        };
        let mut blocks = TerrainBlocks::new(planet, biomes, &features, generator);
        if let Some(network) = &galleries {
            blocks.cover_states.extend(network.growth());
        }
        let mut terrain = Self {
            seed,
            forests: forests(seed, planet.shape.height(), &features),
            bed_patches: planet
                .bed_patches
                .clone()
                .map(|p| (p, defaria_core::perlin::Perlin::new(seed ^ 0xB3D0_15EA))),
            cave_cover: planet
                .cave_cover
                .map(|c| (c, defaria_core::perlin::Perlin::new(seed ^ 0xBED5_7E11))),
            sites: planet
                .sites
                .iter()
                .map(|(min, structure)| Placed {
                    min: *min,
                    size: structure.size,
                    turns: 0,
                    structure: structure.clone(),
                })
                .collect(),
            settlements: features
                .iter()
                .filter_map(|f| f.structures.clone())
                .map(|structures| Settlements::new(seed, structures))
                .collect(),
            start: std::sync::OnceLock::new(),
            lodes: Lodes::new(
                seed,
                features
                    .iter()
                    .flat_map(|f| f.veins.iter().cloned())
                    .collect(),
            ),
            ponds: Ponds::new(
                seed,
                features
                    .iter()
                    .flat_map(|f| f.pools.iter().cloned())
                    .collect(),
            ),
            outcrops: Outcrops::new(
                seed,
                features
                    .iter()
                    .flat_map(|f| f.rocks.iter().cloned())
                    .collect(),
            ),
            density,
            strata: planet
                .strata
                .as_ref()
                .map(|s| geology::Geology::new(seed, s, planet.sea.level)),
            carver,
            galleries,
            rock_line,
            climate: matches!(planet.shape, Shape::Masses(_))
                .then(climate)
                .flatten(),
            blocks,
            grounds: Cache::new(GROUNDS_KEPT),
            plans: Cache::new(PLANS_KEPT),
        };
        // Finding a dry start only needs heights, which are independent
        // of caves. If it moved, rebuild any cached mouths around it.
        if terrain.galleries.is_some() {
            let center = terrain.clearing_center();
            if let Some(network) = &mut terrain.galleries
                && network.spawn != center
            {
                network.spawn = center;
                terrain.grounds = Cache::new(GROUNDS_KEPT);
            }
        }
        terrain
    }

    /// The biome of a `masses` column at `(x, z)`, which has none of the
    /// land's own climate: it's taken to be 0.
    fn masses_biome(&self, x: i32, z: i32) -> biome::Blend {
        (self.climate.as_ref()).map_or(biome::Blend::PLANET, |climate| {
            climate.at(x as f32 + 0.5, z as f32 + 0.5, 0.0, 0.0, 0.0, 0.0)
        })
    }

    /// The structures reaching into the columns from `min` to `max`.
    fn settled(&self, min: IVec2, max: IVec2) -> Vec<Placed> {
        let candidates = |group: &Settlements, low, high| {
            group.reaching(low, high, |x, z| {
                let column = self.column_at(x, z);
                group
                    .biome()
                    .is_none_or(|b| b == column.biome)
                    .then(|| column.top_height(self.blocks.sea.level, self.rock_line))
                    .flatten()
            })
        };
        let mut placed: Vec<_> = self
            .sites
            .iter()
            .filter(|s| s.reaches(min, max))
            .cloned()
            .collect();
        for (index, group) in self.settlements.iter().enumerate() {
            for site in candidates(group, min, max) {
                // Compare whole boxes, even outside this window. Earlier candidates
                // reserve their footprint whether or not they themselves survive.
                let low = site.min.xz();
                let high = low + site.size.xz() - 1;
                if !self.sites.iter().any(|s| s.reaches(low, high))
                    && !self.settlements[..index]
                        .iter()
                        .any(|earlier| !candidates(earlier, low, high).is_empty())
                {
                    placed.push(site);
                }
            }
        }
        placed
    }

    /// Every structure reaching into the columns from `min` to `max`,
    /// both included.
    #[cfg(any(test, feature = "test-support"))]
    pub fn structures(&self, min: IVec2, max: IVec2) -> Vec<Placed> {
        self.settled(min, max)
    }

    /// The trees reaching into the columns from `min` to `max`: each
    /// forests' in turn, a biome's only in it.
    fn reaching(&self, min: IVec2, max: IVec2) -> Vec<Tree> {
        let mut trees = Vec::new();
        for (forests, biome, first) in &self.forests {
            let top = |x: i32, z: i32| {
                let column = self.column_at(x, z);
                let sea = self.blocks.sea.level;
                (biome.is_none_or(|biome| column.surface_biome == biome))
                    .then(|| column.top_height(sea, self.rock_line))
                    .flatten()
            };
            trees.extend(forests.reaching(min, max, top).into_iter().map(|mut tree| {
                tree.kind += first;
                tree
            }));
        }
        if trees.iter().any(|tree| tree.limbs.is_some()) {
            // Rock formations stand clear of trunks, not of branches,
            // which may be as far again as their trees are.
            let reach = IVec2::splat(2 * defaria_core::content::MAX_TREE_REACH);
            let rocks = self.rocks_reaching(min - reach, max + reach);
            let sea = self.blocks.sea.level;
            for tree in &mut trees {
                tree.shed(|log| {
                    log.y >= self.top(log.x, log.z).max(sea)
                        && !rocks.iter().any(|rock| rock.blocks.contains(&log))
                });
            }
        }
        trees
    }

    /// The height of the highest top the generator makes in the column at
    /// `(x, z)`: its highest solid voxel is at `top - 1`. Where new players
    /// are put on the ground from (`spawn`), so they start on the highest
    /// land, not under it.
    pub fn top(&self, x: i32, z: i32) -> i32 {
        self.column_at(x, z).top
    }

    /// Whether the column at `(x, z)` is dry land: its highest top above
    /// the sea's level, not the shore level with it.
    pub fn dry(&self, x: i32, z: i32) -> bool {
        self.top(x, z) > self.blocks.sea.level
    }

    /// The dry column ([`Terrain::dry`]) nearest `at`, by straight-line
    /// distance, within `reach` columns along each axis: `at` itself if
    /// it's dry. Ties go to the first in a fixed order, so it's the same
    /// every time. `None` if there's only sea that far.
    pub fn nearest_dry(&self, at: IVec2, reach: i32) -> Option<IVec2> {
        let mut best: Option<(i64, IVec2)> = None;
        for ring in 0..=reach {
            // Nothing on this ring or beyond is nearer than `ring`.
            if best.is_some_and(|(d, _)| d < i64::from(ring) * i64::from(ring)) {
                break;
            }
            for offset in ring_offsets(ring) {
                let column = at + offset;
                let d = i64::from(offset.x).pow(2) + i64::from(offset.y).pow(2);
                if best.is_none_or(|(best, _)| d < best) && self.dry(column.x, column.y) {
                    best = Some((d, column));
                }
            }
        }
        best.map(|(_, column)| column)
    }

    /// The column players start at, which pools and rocks keep clear of.
    fn clearing_center(&self) -> IVec2 {
        crate::spawn::Start::on(self).feet.floor().as_ivec3().xz()
    }

    /// Same sample as the ground and regional features, including negative columns.
    pub fn region(&self, at: IVec2) -> u8 {
        self.column_at(at.x, at.y).biome
    }

    /// The column at `(x, z)`, from its chunk column's ground.
    fn column_at(&self, x: i32, z: i32) -> Column {
        let size = CHUNK_SIZE as i32;
        let at = IVec2::new(x, z);
        let ground = self.ground(at.div_euclid(IVec2::splat(size)));
        let local = at.rem_euclid(IVec2::splat(size));
        ground.columns[(local.y * size + local.x) as usize]
    }

    /// Every tree reaching into the columns from `min` to `max`, both
    /// included, in the order they're placed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn trees(&self, min: IVec2, max: IVec2) -> Vec<Tree> {
        self.reaching(min, max)
    }

    /// The height of the ground in the column at `(x, z)`: its highest
    /// solid voxel is at `y = height - 1`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn height(&self, x: i32, z: i32) -> i32 {
        self.column_at(x, z).top
    }

    /// Whether the column at `(x, z)` is bare rock at its top, without
    /// soil.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_rock(&self, x: i32, z: i32) -> bool {
        let column = self.column_at(x, z);
        column.bare(column.top, self.rock_line)
    }

    /// The ground's voxel at a world position, worked out on its own
    /// (from a lattice of its own column), without trees, structures or
    /// galleries. Use the chunk-backed `generated` helper for galleries.
    #[cfg(any(test, feature = "test-support"))]
    pub fn ground_voxel(&self, pos: IVec3) -> BlockState {
        let column = self.column_at(pos.x, pos.z);
        let (low, high) = (pos.y - 1, pos.y + 1 + self.blocks.deepest);
        let fields = self.fields(&[column], pos.xz(), pos.xz(), low, high);
        let mut found = BlockState::AIR;
        self.column_voxels(
            &column,
            pos.xz(),
            pos.y,
            pos.y + 1,
            &fields,
            &self.section(pos),
            |_, state| found = state,
        );
        found
    }

    /// The first band of veins reaching the columns from `min` to `max`,
    /// both included, in the order they're placed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn veins(&self, min: IVec2, max: IVec2) -> Vec<PlacedVein> {
        self.veins_between(min, max, None)
    }

    fn veins_between(&self, min: IVec2, max: IVec2, window: Option<(i32, i32)>) -> Vec<PlacedVein> {
        self.lodes.reaching(
            min,
            max,
            self.blocks.sea.level,
            window,
            |x, z| self.top(x, z),
            |x, z| self.column_at(x, z).biome,
        )
    }

    /// The voxel at a world position, worked out on its own, trees, rock
    /// formations, veins and all, but for structures, pools and galleries.
    /// For galleries use the chunk-backed `generated` helper.
    #[cfg(any(test, feature = "test-support"))]
    pub fn voxel(&self, pos: IVec3) -> BlockState {
        let mut voxel = self.ground_voxel(pos);
        for vein in self.veins_between(pos.xz(), pos.xz(), Some((pos.y, pos.y))) {
            let veins = &self.lodes.veins()[vein.kind];
            if vein.blocks.contains(&pos)
                && veins.vein.replaces(voxel)
                && within_placement(
                    veins,
                    self.column_at(pos.x, pos.z),
                    pos.y,
                    self.blocks.sea.level,
                )
            {
                voxel = self.section(pos).at(veins.vein.block, pos);
            }
        }
        let reach = IVec2::splat(defaria_core::content::MAX_TREE_REACH);
        let rocks = self.rocks_reaching(pos.xz() - reach, pos.xz() + reach);
        if voxel != self.blocks.sea.fluid
            && let Some(rock) = rocks.iter().rfind(|rock| rock.blocks.contains(&pos))
        {
            return self
                .section(pos)
                .at(self.outcrops.rocks()[rock.kind].rock.block, pos);
        }
        // Trees never go into the ground or the sea.
        if self.blocks.rank(voxel) == 3 {
            return voxel;
        }
        for tree in self.trees(pos.xz(), pos.xz()) {
            if rocks
                .iter()
                .any(|rock| rock.covers(tree.root.x, tree.root.z))
            {
                continue;
            }
            for &(at, part) in &tree.parts {
                if at == pos
                    && let Some(state) = self.blocks.planted(tree.kind, part, voxel)
                {
                    voxel = state;
                }
            }
        }
        voxel
    }

    /// The ground of the chunk column `column` (chunk coordinates): its
    /// 16×16 columns.
    fn ground(&self, column: IVec2) -> Arc<Ground> {
        self.grounds
            .get_or_make(column, || self.make_ground(column))
    }

    /// Which of what `cover` chooses among goes at `(x, z)`, on ground
    /// `height` high: by the pick of the trees it's beside.
    fn cover_kind<'a>(
        &self,
        cover: &'a Cover,
        x: i32,
        z: i32,
        height: i32,
    ) -> Option<&'a CoverKind> {
        let (forests, ..) = (self.forests.iter()).find(|(_, biome, _)| *biome == cover.biome)?;
        let pick = forests.pick(x, z, height);
        (cover.kinds.iter()).find(|kind| (kind.from..kind.to).contains(&pick))
    }

    // A biome's own covers first, then the planet's: on each kind of
    // ground, the first standing on it whose chance comes up, each by
    // its own roll. `height` is the ground's, which with where it is
    // says which trees grow there.
    fn cover(&self, x: i32, z: i32, biome: u8, height: i32, rock: BlockState) -> Covers {
        let covers = &self.blocks.covers;
        let own = covers.iter().filter(|(c, _)| c.biome == Some(biome));
        let planets = covers.iter().filter(|(c, _)| c.biome.is_none());
        let ground = self.blocks.ground_of(biome);
        let mut found = Covers::default();
        for (c, salt) in own.chain(planets) {
            let mut roll = hash(self.seed ^ salt, x, z);
            if roll % 1000 >= c.per_thousand {
                continue;
            }
            let blocks = match c.kinds.is_empty() {
                true => &c.blocks[..],
                false => match self.cover_kind(c, x, z, height) {
                    Some(kind) => &c.blocks[kind.blocks.clone()],
                    None => continue,
                },
            };
            // Mixed again, as only a few rolls get here.
            let pick = splitmix64(&mut roll) % blocks.len() as u64;
            let block = blocks[pick as usize];
            for (on, found, allowed) in [
                (ground.top, &mut found.top, true),
                (ground.shore, &mut found.shore, !c.top_only),
                (rock, &mut found.rock, !c.top_only),
            ] {
                if allowed && found.is_none() && c.on.contains(&on) {
                    *found = Some(block);
                }
            }
        }
        found
    }

    // The exposed bank keeps its surface details. Submerged sediment
    // follows a single patch through the column, even across chunk seams.
    fn bed_patch(&self, at: IVec2) -> Option<BlockState> {
        let (patch, noise) = self.bed_patches.as_ref()?;
        let p = (at.as_vec2() + 0.5) / patch.scale;
        (noise.fbm(p.x, p.y, 3) >= patch.threshold).then_some(patch.sediment)
    }

    fn make_ground(&self, column: IVec2) -> Ground {
        let size = CHUNK_SIZE as i32;
        let origin = column * size;
        let mut columns: Vec<Column> = match &self.density {
            Density::Land { shape, .. } => {
                // One noise lookup per column, not per voxel, with a column
                // more on each side for telling cliffs.
                let padded = size + 2;
                let samples: Vec<Sample> = (0..padded * padded)
                    .map(|i| shape.sample(origin.x + i % padded - 1, origin.y + i / padded - 1))
                    .collect();
                let sample = |x: i32, z: i32| {
                    samples[((z - origin.y + 1) * padded + x - origin.x + 1) as usize]
                };
                let sea = self.blocks.sea.level;
                let height = |x: i32, z: i32| sample(x, z).surface.round() as i32;
                let wet = |x: i32, z: i32| height(x, z) <= sea;
                let sunk = |x: i32, z: i32| height(x, z) <= sea - FLOODED_UNDER;
                // Under the sea, only well under it with its neighbours,
                // so no flooded pit opens in a beach; under land, only
                // with no sea beside it.
                let deep = |x: i32, z: i32| {
                    let near = NEIGHBOURS.iter().map(|&(dx, dz)| (x + dx, z + dz));
                    match wet(x, z) {
                        true => sunk(x, z) && near.into_iter().all(|(x, z)| sunk(x, z)),
                        false => near.into_iter().all(|(x, z)| !wet(x, z)),
                    }
                };
                (0..size * size)
                    .map(|i| {
                        let (x, z) = (origin.x + i % size, origin.y + i / size);
                        let here = sample(x, z);
                        let level = here.surface.round() as i32;
                        let band = |x, z| Band::Land {
                            height: height(x, z),
                            amount: self.density.amount(sample(x, z).rugged),
                        };
                        let gallery_roof = self.galleries.as_ref().map_or(i32::MAX, |network| {
                            // Leave rock beside possible sea voxels across chunk edges too.
                            let lowest = NEIGHBOURS
                                .iter()
                                .map(|&(dx, dz)| band(x + dx, z + dz).floor())
                                .fold(band(x, z).floor(), i32::min);
                            network.roof(IVec2::new(x, z), lowest)
                        });
                        let caves =
                            (self.carver.is_some() || self.galleries.is_some()).then(|| {
                                ColumnCaves {
                                    gallery_roof,
                                    surface: level,
                                    wet: wet(x, z),
                                    deep: deep(x, z),
                                    open: false,
                                }
                            });
                        Column {
                            caves,
                            band: band(x, z),
                            steep: shape.is_steep(
                                NEIGHBOURS.map(|(dx, dz)| sample(x + dx, z + dz).surface),
                            ),
                            biome: here.biome,
                            surface_biome: here.surface_biome,
                            cover: Covers::default(),
                            top: level,
                        }
                    })
                    .collect()
            }
            Density::Masses { floor, ceiling, .. } => (0..size * size)
                .map(|i| (origin.x + i % size, origin.y + i / size))
                .map(|(x, z)| {
                    let biome = self.masses_biome(x, z);
                    Column {
                        band: Band::Masses {
                            floor: *floor,
                            ceiling: *ceiling,
                        },
                        steep: false,
                        cover: Covers::default(),
                        top: *ceiling,
                        caves: None,
                        biome: biome.biome,
                        surface_biome: biome.surface,
                    }
                })
                .collect(),
        };
        // Where the ground is 3D, its top is the highest solid voxel.
        let max = origin + IVec2::splat(size - 1);
        if let Some(lattice) = self.lattice(&columns, origin, max, i32::MIN, i32::MAX) {
            for (i, column) in columns.iter_mut().enumerate() {
                if !column.band.is_3d() {
                    continue;
                }
                let (x, z) = (origin.x + i as i32 % size, origin.y + i as i32 / size);
                let band = column.band;
                column.top = (band.floor()..band.ceiling())
                    .rev()
                    .find(|&y| band.solid(&self.density, Some(&lattice), IVec3::new(x, y, z)))
                    .unwrap_or(band.floor())
                    + 1;
            }
        }
        for (i, column) in columns.iter_mut().enumerate() {
            let (x, z) = (origin.x + i as i32 % size, origin.y + i as i32 / size);
            column.cover = self.cover(
                x,
                z,
                column.surface_biome,
                column.top,
                self.blocks.ground_of(column.surface_biome).rock,
            );
        }
        // Where a cave opens at the top, nothing grows.
        let tops = columns.iter().map(|c| c.top - 1);
        let (low, high) = (tops.clone().min().unwrap_or(0), tops.max().unwrap_or(0));
        if let (Some(carver), Some(noise)) = (
            &self.carver,
            self.cave_noise(&columns, origin, max, low, high),
        ) {
            for (i, column) in columns.iter_mut().enumerate() {
                let (x, z) = (origin.x + i as i32 % size, origin.y + i as i32 / size);
                let at = IVec3::new(x, column.top - 1, z);
                let carved = self.carved(carver, column, &noise, at);
                if let Some(caves) = &mut column.caves {
                    caves.open = carved;
                }
            }
        }
        if let Some(network) = &self.galleries {
            network.mouths(origin, &mut columns);
        }
        Ground { origin, columns }
    }

    /// All the noise the voxels of the columns from `min` to `max` of
    /// `columns`, from `low` to `high` (both included), are worked out
    /// from: the 3D density's and the caves'.
    fn fields(&self, columns: &[Column], min: IVec2, max: IVec2, low: i32, high: i32) -> Fields {
        Fields {
            density: self.lattice(columns, min, max, low, high),
            caves: self.cave_noise(columns, min, max, low, high),
        }
    }

    /// The caves' noise over the columns from `min` to `max` of
    /// `columns`, from `low` to `high`, where caves may be there.
    fn cave_noise(
        &self,
        columns: &[Column],
        min: IVec2,
        max: IVec2,
        low: i32,
        high: i32,
    ) -> Option<CaveNoise> {
        let carver = self.carver.as_ref()?;
        let surfaces = columns
            .iter()
            .filter_map(|c| c.caves.map(|caves| caves.surface));
        let (lowest, highest) = (surfaces.clone().min()?, surfaces.max()?);
        // From the caves' depth under the lowest surface to just under the
        // highest.
        let (low, high) = (low.max(lowest - carver.depth()), high.min(highest - 1));
        (low <= high).then(|| {
            carver.sample(
                IVec3::new(min.x, low, min.y),
                IVec3::new(max.x, high, max.y),
            )
        })
    }

    /// Whether the voxel at `pos` in `column` is carved out of the ground,
    /// with `noise` over it.
    fn carved(&self, carver: &Carver, column: &Column, noise: &CaveNoise, pos: IVec3) -> bool {
        let Some(caves) = column.caves else {
            return false;
        };
        (pos.y >= self.blocks.sea.level || caves.deep)
            && carver.carved(noise, pos, caves.surface - pos.y)
    }

    /// The 3D noise over the columns from `min` to `max` of `columns`,
    /// for heights `low` to `high` (both included), where any of them is
    /// 3D there: None where none is.
    fn lattice(
        &self,
        columns: &[Column],
        min: IVec2,
        max: IVec2,
        low: i32,
        high: i32,
    ) -> Option<Lattice> {
        let field = self.density.field()?;
        let (floor, ceiling) = (columns.iter().filter(|c| c.band.is_3d()))
            .map(|c| (c.band.floor(), c.band.ceiling()))
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))?;
        // Only between a floor and a ceiling is anything 3D.
        let (low, high) = (low.max(floor + 1), high.min(ceiling - 1));
        (low <= high).then(|| {
            Lattice::new(
                field,
                IVec3::new(min.x, low, min.y),
                IVec3::new(max.x, high, max.y),
            )
        })
    }

    /// Classifies the voxels of `column`, at `at`, from height `y0` to
    /// `y1` (excluded), giving each to `out` from the top down: the sea's
    /// fluid, the cover, the ground's layers or air. Each solid voxel's
    /// layer is by how deep it is under the air above it: the top, then
    /// `depth` of soil (or the shore's, at and under the sea's edge), then
    /// rock, and rock to the top where it's bare (high up, or a cliff).
    /// Caves are carved out of it after, so their floors are rock: dry,
    /// or the sea's fluid where it floods them. `fields` hold the noise
    /// from `y0 - 1` to `y1 + depth`.
    fn column_voxels(
        &self,
        column: &Column,
        at: IVec2,
        y0: i32,
        y1: i32,
        fields: &Fields,
        section: &geology::Section<'_>,
        mut out: impl FnMut(i32, BlockState),
    ) {
        let (sea, blocks) = (self.blocks.sea.level, &self.blocks);
        let ground = blocks.ground_of(column.surface_biome);
        let depth = ground.depth;
        let high = y1 + depth;
        let pos = |y: i32| IVec3::new(at.x, y, at.y);
        let lattice = fields.density.as_ref();
        let is_solid = |y: i32| (column.band).solid(&self.density, lattice, pos(y));
        let carved = |y: i32| match (&self.carver, &fields.caves) {
            (Some(carver), Some(noise)) => self.carved(carver, column, noise, pos(y)),
            _ => false,
        };
        let wet = column.caves.is_some_and(|caves| caves.wet);
        // The solid voxels right above, as many as matter: past `depth`
        // it's rock whatever's further up, so above `high` they're taken
        // to be that many.
        let mut run = depth + 1;
        let patch = std::cell::OnceCell::new();
        for y in (y0..=high).rev() {
            let here = is_solid(y);
            if y < y1 {
                let state = if here && carved(y) {
                    if y < sea && wet {
                        blocks.sea.fluid
                    } else if let Some((cover, patches)) = &self.cave_cover
                        && !column.caves.is_some_and(|c| c.open)
                        && y <= column.top - cover.below
                        && hash(self.seed ^ y as u64, at.x, at.y) % 1000 < cover.per_thousand
                        && patches.fbm3(
                            at.x as f32 / cover.scale,
                            y as f32 / cover.scale,
                            at.y as f32 / cover.scale,
                            2,
                        ) >= cover.threshold
                    {
                        // Both samples are in the field's halo, including across chunk edges.
                        let rock = |y| is_solid(y) && !carved(y);
                        cover
                            .floor
                            .filter(|_| rock(y - 1))
                            .or_else(|| cover.ceiling.filter(|_| rock(y + 1)))
                            .unwrap_or(BlockState::AIR)
                    } else {
                        BlockState::AIR
                    }
                } else if here {
                    // The top of the solid run this voxel is in.
                    let top = y + run;
                    if run > depth || column.bare(top + 1, self.rock_line) {
                        section.at(ground.rock, pos(y))
                    } else if top + 1 < sea {
                        patch
                            .get_or_init(|| self.bed_patch(at))
                            .map_or(ground.bed, |s| section.at(s, pos(y)))
                    } else if top < sea {
                        ground.shore
                    } else if run == 0 {
                        ground.top
                    } else {
                        ground.soil
                    }
                } else if y < sea {
                    blocks.sea.fluid
                } else if !column.steep
                    && is_solid(y - 1)
                    && !carved(y - 1)
                    && !(y == column.top && column.caves.is_some_and(|c| c.open))
                    && let Some(cover) = if y >= self.rock_line {
                        // Exposed strata can support different ground cover.
                        let below = pos(y - 1);
                        let rock = if y.rem_euclid(CHUNK_SIZE as i32) == 0 {
                            self.section(below).at(ground.rock, below)
                        } else {
                            section.at(ground.rock, below)
                        };
                        if rock == ground.rock {
                            column.cover.rock
                        } else {
                            self.cover(at.x, at.y, column.surface_biome, column.top, rock)
                                .rock
                        }
                    } else if y > sea {
                        column.cover.top
                    } else {
                        column.cover.shore
                    }
                {
                    if y.rem_euclid(CHUNK_SIZE as i32) == 0 {
                        self.section(pos(y - 1)).at(cover, pos(y - 1))
                    } else {
                        section.at(cover, pos(y - 1))
                    }
                } else {
                    BlockState::AIR
                };
                out(y, state);
            }
            run = if here { (run + 1).min(depth + 1) } else { 0 };
        }
    }

    /// Lays out the chunk column `column` (chunk coordinates): its ground,
    /// and the trees and structures reaching into it. What every chunk of
    /// it starts from, and [`Terrain::span`] too.
    fn plan(&self, column: IVec2) -> Arc<Plan> {
        self.plans.get_or_make(column, || {
            let ground = self.ground(column);
            let (min, max) = (ground.min(), ground.max());
            // The pools any tree reaching in might stand in too, and those
            // whose rims, a block outside them, reach in.
            let reach = IVec2::splat(defaria_core::content::MAX_TREE_REACH.max(1));
            let margin = if self.galleries.is_some() {
                reach.max(IVec2::splat(galleries::BASIN_REACH))
            } else {
                reach
            };
            let pools = self.pools_reaching(min - margin, max + margin);
            // And the rock formations, which no tree grows out of.
            let rocks = self.rocks_reaching(min - reach, max + reach);
            let mut trees = self.reaching(min, max);
            trees.retain(|tree| {
                let (x, z) = (tree.root.x, tree.root.z);
                !(pools.iter()).any(|pool| pool.open && pool.covers(x, z))
                    && !rocks.iter().any(|rock| rock.covers(x, z))
            });
            Plan {
                structures: self.settled(min, max),
                trees,
                pools,
                rocks,
                ground,
            }
        })
    }

    /// The pools reaching into the columns from `min` to `max`, both
    /// included, in the order they're placed.
    fn pools_reaching(&self, min: IVec2, max: IVec2) -> Vec<PlacedPool> {
        if self.ponds.is_empty() {
            return Vec::new();
        }
        let blocked = |low: IVec2, high: IVec2| {
            (self.settled(low, high).iter()).any(|placed| {
                let (from, to) = (placed.min.xz(), placed.min.xz() + placed.size.xz() - 1);
                from.cmple(high).all() && to.cmpge(low).all()
            })
        };
        self.ponds.reaching(
            min,
            max,
            |x, z| self.top(x, z),
            self.blocks.sea.level,
            self.clearing_center(),
            |x, z| self.column_at(x, z).biome,
            blocked,
        )
    }

    /// Every pool reaching into the columns from `min` to `max`, both
    /// included, in the order they're placed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn pools(&self, min: IVec2, max: IVec2) -> Vec<PlacedPool> {
        self.pools_reaching(min, max)
    }

    /// The rock formations reaching into the columns from `min` to `max`,
    /// both included, in the order they're placed.
    fn rocks_reaching(&self, min: IVec2, max: IVec2) -> Vec<PlacedRock> {
        if self.outcrops.is_empty() {
            return Vec::new();
        }
        // A formation in a pool sunk into the land would rest on its
        // fluid, and one in a structure would stand through it. Every box a
        // formation reaching in may ask about is within twice its reach.
        let reach = IVec2::splat(2 * defaria_core::content::ROCK_REACH);
        let basins: std::collections::HashSet<IVec2> =
            (self.pools_reaching(min - reach, max + reach).iter())
                .filter(|pool| pool.open)
                .flat_map(|pool| pool.fluid.iter().chain(&pool.air).map(|pos| pos.xz()))
                .collect();
        let structures = self.settled(min - reach, max + reach);
        let blocked = |low: IVec2, high: IVec2| {
            // What's asked about is within what was worked out.
            debug_assert!((min - reach).cmple(low).all() && high.cmple(max + reach).all());
            let inside = |at: &IVec2| at.cmpge(low).all() && at.cmple(high).all();
            basins.iter().any(inside)
                || (structures.iter()).any(|placed| {
                    let (from, to) = (placed.min.xz(), placed.min.xz() + placed.size.xz() - 1);
                    from.cmple(high).all() && to.cmpge(low).all()
                })
        };
        let sea = self.blocks.sea.level;
        // Nothing stands over a cave's mouth.
        let top = |x: i32, z: i32| {
            let column = self.column_at(x, z);
            (!column.caves.is_some_and(|caves| caves.open)).then_some(column.top)
        };
        (self.outcrops).reaching(
            min,
            max,
            top,
            sea,
            self.clearing_center(),
            |x, z| self.column_at(x, z).biome,
            blocked,
        )
    }

    /// Every rock formation reaching into the columns from `min` to
    /// `max`, both included, in the order they're placed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn rocks(&self, min: IVec2, max: IVec2) -> Vec<PlacedRock> {
        self.rocks_reaching(min, max)
    }

    /// Below the result's `full_below`, every chunk of the chunk column
    /// `column` the terrain fills is all its rock (`rock`), but for the
    /// veins in it (whose blocks the tracker takes to stop the sky as the
    /// rock does), and above
    /// `empty_above` all air: what the surface tracker
    /// (`light::surface`) asks to skip generating chunks it knows the
    /// answer for.
    pub fn span(&self, column: IVec2) -> Span {
        self.span_of(&self.plan(column))
    }

    /// [`Self::span`] of a chunk column's plan.
    fn span_of(&self, plan: &Plan) -> Span {
        let surface_below = plan.surface_below(&self.blocks);
        let full_below = if self.galleries.is_some() {
            i32::MIN
        } else {
            self.carver.as_ref().map_or(surface_below, |carver| {
                surface_below.min(plan.caves_below(carver))
            })
        };
        Span {
            full_below,
            surface_below,
            empty_above: plan.empty_above(&self.blocks),
            rock: self.blocks.ground.rock,
        }
    }

    /// Fills one chunk of the world.
    pub fn chunk(&self, coord: ChunkCoord) -> Chunk {
        let origin = coord.origin();
        let size = CHUNK_SIZE as i32;
        let plan = self.plan(origin.xz().div_euclid(IVec2::splat(size)));
        let inside = |x: i32, z: i32| plan.ground.inside(x, z);
        // Most chunks are all sky or all rock (but for veins); skip the
        // voxel loop. Trees only fill air, so an all-rock chunk has none,
        // unless a structure sinks into it.
        if origin.y > plan.empty_above(&self.blocks) {
            return Chunk::default();
        }
        let section = self.section(origin);
        // Galleries carve after the initial fill, so even at great depths
        // we can start with compressed solid rock.
        let span = self.span_of(&plan);
        let solid_below = if self.galleries.is_some() {
            span.surface_below
        } else {
            span.full_below
        };
        if section.uniform() && origin.y + size <= solid_below {
            let mut chunk = Chunk::filled(section.at(self.blocks.ground.rock, origin));
            self.put_veins(&mut chunk, &plan.ground, origin, &section);
            if let Some(network) = &self.galleries {
                network.carve(self, &mut chunk, &plan, origin, &section);
            }
            self.put_pools(&mut chunk, &plan, origin, &section);
            self.put_rocks(&mut chunk, &plan, origin, &section);
            return chunk;
        }
        let columns = &plan.ground.columns;
        let (y0, y1) = (origin.y, origin.y + size);
        let (min, max) = (plan.ground.min(), plan.ground.max());
        let fields = self.fields(columns, min, max, y0 - 1, y1 + self.blocks.deepest);
        let mut chunk = Chunk::default();
        for (i, column) in columns.iter().enumerate() {
            let (x, z) = (i % CHUNK_SIZE, i / CHUNK_SIZE);
            let at = min + IVec2::new(x as i32, z as i32);
            self.column_voxels(column, at, y0, y1, &fields, &section, |y, voxel| {
                let y = (y - y0) as usize;
                // The sea goes in the voxel's fluid, with air for its block.
                if voxel == self.blocks.sea.fluid && !voxel.is_air() {
                    let pos = IVec3::new(x as i32, y as i32, z as i32);
                    // All of it but the voxels at its surface full.
                    let sea = &self.blocks.sea;
                    let at_surface = y0 + pos.y == sea.level - 1;
                    let amount = if at_surface { sea.fill } else { FULL_FLUID };
                    chunk.start_fluid_at(pos, VoxelFluid::of(voxel, amount), FULL_FLUID);
                } else {
                    chunk.set(x, y, z, voxel);
                }
            });
        }
        // Veins in what they replace, before the trees, which never go
        // into the ground anyway.
        self.put_veins(&mut chunk, &plan.ground, origin, &section);
        if let Some(network) = &self.galleries {
            network.carve(self, &mut chunk, &plan, origin, &section);
        }
        // Pools in the ground and its veins, before the trees, which
        // stand clear of them.
        self.put_pools(&mut chunk, &plan, origin, &section);
        // Rock formations on the ground, before the trees, which stand
        // clear of them.
        self.put_rocks(&mut chunk, &plan, origin, &section);
        for tree in &plan.trees {
            let stem = tree.stem(&self.blocks.trees[tree.kind].id);
            for &(pos, part) in &tree.parts {
                let local = pos - origin;
                // Not into the sea, which is a voxel's fluid, in air.
                if inside(pos.x, pos.z)
                    && (0..size).contains(&local.y)
                    && chunk.fluid_at(local).is_none()
                    // A mod can also scatter this formation's block as
                    // replaceable cover. Its position decides which it is.
                    && !plan.rocks.iter().any(|rock| rock.blocks.contains(&pos))
                {
                    let there = chunk.at(local);
                    if let Some(state) = self.blocks.planted(tree.kind, part, there) {
                        chunk.set_at(local, state);
                        if part.is_log() {
                            chunk.mark_log(local, &stem);
                        } else {
                            chunk.mark_tree(local, &stem);
                        }
                    } else if !part.is_log() && chunk.tree_parts_at(pos).any(|(_, log)| !log) {
                        // Both crowns support the leaf that won this space.
                        chunk.mark_tree(local, &stem);
                    }
                }
            }
        }
        // Structures over everything, sea included.
        let here = |pos: IVec3| {
            let local = pos - origin;
            (inside(pos.x, pos.z) && (0..size).contains(&local.y)).then_some(local)
        };
        for structure in &plan.structures {
            if structure.top() < origin.y || structure.bottom() >= origin.y + size {
                continue;
            }
            for (pos, state) in structure.blocks() {
                if let Some(local) = here(pos) {
                    if structure.structure.fluids.contains(&state) {
                        chunk.set_at(local, BlockState::AIR);
                        chunk.start_fluid_at(local, VoxelFluid::of(state, FULL_FLUID), FULL_FLUID);
                    } else {
                        chunk.set_at(local, state);
                        chunk.set_fluid_at(local, None, 0);
                    }
                }
            }
            for (pos, data) in structure.block_entities() {
                if let Some(local) = here(pos) {
                    chunk.set_block_entity_at(local, data.clone());
                }
            }
        }
        chunk
    }
}

impl Terrain {
    /// Puts the veins reaching into the chunk at `origin` of the chunk
    /// column `ground` in the blocks they replace there.
    fn put_veins(
        &self,
        chunk: &mut Chunk,
        ground: &Ground,
        origin: IVec3,
        section: &geology::Section<'_>,
    ) {
        let size = CHUNK_SIZE as i32;
        for vein in self.veins_between(
            ground.min(),
            ground.max(),
            Some((origin.y, origin.y + size - 1)),
        ) {
            let placement = &self.lodes.veins()[vein.kind];
            let kind = &placement.vein;
            for &pos in &vein.blocks {
                let local = pos - origin;
                if ground.inside(pos.x, pos.z)
                    && (0..size).contains(&local.y)
                    && chunk.fluid_at(local).is_none()
                    && kind.replaces(chunk.at(local))
                    && within_placement(
                        placement,
                        ground.columns[(local.z * size + local.x) as usize],
                        pos.y,
                        self.blocks.sea.level,
                    )
                {
                    chunk.set_at(local, section.at(kind.block, pos));
                }
            }
        }
    }
}

impl Terrain {
    /// Puts the pools of `plan` reaching into the chunk at `origin` in it,
    /// and closes them: a voxel beside one that would let its fluid out
    /// (one with a fluid, or one beside or under its fluid, or over it
    /// below its surface, that isn't the ground) becomes its rim.
    fn put_pools(
        &self,
        chunk: &mut Chunk,
        plan: &Plan,
        origin: IVec3,
        section: &geology::Section<'_>,
    ) {
        let size = CHUNK_SIZE as i32;
        let local = |pos: IVec3| {
            let local = pos - origin;
            (plan.ground.inside(pos.x, pos.z) && (0..size).contains(&local.y)).then_some(local)
        };
        const SIDES: [IVec3; 6] = [
            IVec3::X,
            IVec3::NEG_X,
            IVec3::Z,
            IVec3::NEG_Z,
            IVec3::NEG_Y,
            IVec3::Y,
        ];
        for pool in &plan.pools {
            let kind = &self.ponds.pools()[pool.kind].pool;
            for &pos in &pool.air {
                if let Some(at) = local(pos) {
                    chunk.set_at(at, BlockState::AIR);
                    chunk.set_fluid_at(at, None, 0);
                }
            }
            for &pos in &pool.fluid {
                if let Some(at) = local(pos) {
                    chunk.set_at(at, BlockState::AIR);
                    let at_surface = pos.y == pool.surface;
                    let amount = if at_surface { kind.fill } else { FULL_FLUID };
                    chunk.start_fluid_at(at, VoxelFluid::of(kind.fluid, amount), FULL_FLUID);
                }
            }
            for (&pos, is_fluid) in (pool.fluid.iter().map(|pos| (pos, true)))
                .chain(pool.air.iter().map(|pos| (pos, false)))
            {
                for side in SIDES {
                    let next = pos + side;
                    // The plan also includes pools in neighboring columns and
                    // at other depths. Only look up neighbors we can write.
                    let Some(at) = local(next) else {
                        continue;
                    };
                    if pool.contains(next) {
                        continue;
                    }
                    // Over its fluid, below its surface, the fluid would
                    // rise to level with the rest.
                    let holds = side != IVec3::Y || pos.y < pool.surface;
                    let open = chunk.fluid_at(at).is_some()
                        || (is_fluid && holds && self.blocks.rank(chunk.at(at)) < 3);
                    if open {
                        chunk.set_at(at, section.at(kind.rim, next));
                        chunk.set_fluid_at(at, None, 0);
                    } else if side.y != 0 && self.blocks.is_cover(chunk.at(at)) {
                        // Excavating the pool removed the floor or ceiling
                        // that could have supported this cave growth.
                        chunk.set_at(at, BlockState::AIR);
                    }
                }
            }
        }
    }
}

impl Terrain {
    /// Puts the rock formations of `plan` reaching into the chunk at
    /// `origin` in it, over anything but a fluid.
    fn put_rocks(
        &self,
        chunk: &mut Chunk,
        plan: &Plan,
        origin: IVec3,
        section: &geology::Section<'_>,
    ) {
        let size = CHUNK_SIZE as i32;
        for rock in &plan.rocks {
            let block = self.outcrops.rocks()[rock.kind].rock.block;
            for &pos in &rock.blocks {
                let local = pos - origin;
                if plan.ground.inside(pos.x, pos.z)
                    && (0..size).contains(&local.y)
                    && chunk.fluid_at(local).is_none()
                {
                    chunk.set_at(local, section.at(block, pos));
                }
            }
        }
    }
}

/// Chunk columns' worked-out ground or plans, kept a while, since every
/// chunk of a column and the trees and structures of the columns around
/// it ask again. At capacity, evict only the oldest entry so nearby
/// columns can still reuse the rest.
struct Cache<T> {
    kept: Mutex<Columns<T>>,
    size: usize,
}

struct Columns<T> {
    values: HashMap<IVec2, Arc<T>>,
    order: VecDeque<IVec2>,
}

/// How many chunk columns' ground a [`Terrain`] keeps: about 6 KiB each.
const GROUNDS_KEPT: usize = 2048;
/// How many chunk columns' plans a [`Terrain`] keeps: the trees in them
/// make them up to tens of KiB each.
const PLANS_KEPT: usize = 512;

impl<T> Cache<T> {
    fn new(size: usize) -> Self {
        Self {
            kept: Mutex::new(Columns {
                values: default(),
                order: default(),
            }),
            size,
        }
    }

    /// What's kept for `column`, or `make` made and kept. Made without
    /// the lock held, so other tasks needn't wait.
    fn get_or_make(&self, column: IVec2, make: impl FnOnce() -> T) -> Arc<T> {
        if let Some(found) = self.kept.lock().unwrap().values.get(&column) {
            return found.clone();
        }
        let made = Arc::new(make());
        let mut kept = self.kept.lock().unwrap();
        // Another worker may have inserted it while we worked. Each
        // column in the map must occur exactly once in the queue.
        if let Some(found) = kept.values.get(&column) {
            return found.clone();
        }
        if kept.order.len() == self.size {
            let oldest = kept.order.pop_front().unwrap();
            kept.values.remove(&oldest);
        }
        kept.order.push_back(column);
        kept.values.insert(column, made.clone());
        made
    }
}

/// Where the terrain fills a chunk column from: see [`Terrain::span`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Chunks wholly below this height are all `rock`, but for veins.
    pub full_below: i32,
    /// Chunks wholly below this height are under the ground: all rock, or
    /// caves closed over by the land above. At `full_below` or above it.
    pub surface_below: i32,
    /// Chunks wholly above this height are all air.
    pub empty_above: i32,
    pub rock: BlockState,
}

/// The noise a box of voxels is worked out from: see [`Terrain::fields`].
struct Fields {
    /// The 3D density's, where it's 3D.
    density: Option<Lattice>,
    /// The caves', where there may be caves.
    caves: Option<CaveNoise>,
}

/// Use the local column's own top, even where the vein meets a cliff.
fn within_placement(veins: &content::Veins, column: Column, y: i32, sea: i32) -> bool {
    !veins.contained
        || (veins.biome.is_none_or(|b| b == column.biome)
            && if veins.repeat_below {
                sea - y >= veins.depth.0
            } else {
                (veins.depth.0..=veins.depth.1).contains(&(column.top - 1 - y))
            })
}

/// A chunk column's ground: see [`Terrain::ground`].
struct Ground {
    /// Its first column's world position, `x` and `z`.
    origin: IVec2,
    /// Its columns, `x` fastest.
    columns: Vec<Column>,
}

impl Ground {
    fn min(&self) -> IVec2 {
        self.origin
    }

    fn max(&self) -> IVec2 {
        self.origin + IVec2::splat(CHUNK_SIZE as i32 - 1)
    }

    fn inside(&self, x: i32, z: i32) -> bool {
        let at = IVec2::new(x, z);
        at.cmpge(self.min()).all() && at.cmple(self.max()).all()
    }
}

/// A chunk column laid out: see [`Terrain::plan`].
struct Plan {
    ground: Arc<Ground>,
    /// The structures reaching in.
    structures: Vec<Placed>,
    /// The trees reaching in, but those that would stand in a pool.
    trees: Vec<Tree>,
    /// The pools reaching in.
    pools: Vec<PlacedPool>,
    /// The rock formations reaching in.
    rocks: Vec<PlacedRock>,
}

impl Plan {
    /// Chunks wholly below this are under the ground: under the soil of
    /// the lowest of its columns' floors, and of any structure sunk into
    /// them. All rock but for caves ([`Span::surface_below`]).
    fn surface_below(&self, blocks: &TerrainBlocks) -> i32 {
        let floor = (self.ground.columns.iter())
            .map(|c| c.band.floor())
            .min()
            .unwrap_or(0);
        let deepest = self.structures.iter().map(Placed::bottom).min();
        // A pool sunk into the top is open to the sky down to its floor.
        let basin = (self.pools.iter())
            .filter(|pool| pool.open)
            .flat_map(|pool| pool.fluid.iter().map(|pos| pos.y - 1))
            .min();
        // Solid at the floor and below, so rock `depth` under it.
        (floor - blocks.deepest)
            .min(deepest.unwrap_or(i32::MAX))
            .min(basin.unwrap_or(i32::MAX))
    }

    /// Chunks wholly below this have no caves.
    fn caves_below(&self, carver: &Carver) -> i32 {
        (self.ground.columns.iter())
            .filter_map(|c| c.caves.map(|caves| caves.surface - carver.depth()))
            .min()
            .unwrap_or(i32::MAX)
    }

    /// Chunks wholly above this are all air: over the highest anything
    /// stands and the sea.
    fn empty_above(&self, blocks: &TerrainBlocks) -> i32 {
        self.top().max(blocks.sea.level - 1)
    }

    /// The highest anything stands: the columns (the cover can stand on
    /// the highest, at its top), trees, structures, rock formations and
    /// pools, whose rims
    /// may stand beside their fluid over lower ground.
    fn top(&self) -> i32 {
        let pools = (self.pools.iter()).flat_map(|pool| pool.fluid.iter().map(|pos| pos.y + 1));
        (self.ground.columns.iter().map(|c| c.top))
            .chain(self.trees.iter().map(Tree::top))
            .chain(self.structures.iter().map(Placed::top))
            .chain(self.rocks.iter().map(PlacedRock::top))
            .chain(pools)
            .max()
            .unwrap_or(0)
    }
}

/// One column of the terrain.
#[derive(Debug, Clone, Copy)]
struct Column {
    /// Where it's solid.
    band: Band,
    /// A cliff: bare rock, without soil.
    steep: bool,
    /// The covers on it, where nothing's over it.
    cover: Covers,
    /// Its highest solid voxel is at `top - 1`, before caves.
    top: i32,
    /// Where caves may be carved in it, if the planet has them.
    caves: Option<ColumnCaves>,
    /// Which of the planet's biomes it is (0 without biomes).
    biome: u8,
    /// Local ground and vegetation can cross a regional boundary.
    surface_biome: u8,
}

/// What stands on a column, if anything, by which of its ground's blocks
/// is its top.
#[derive(Debug, Clone, Copy, Default)]
struct Covers {
    top: Option<BlockState>,
    shore: Option<BlockState>,
    rock: Option<BlockState>,
}

/// Where caves may be carved in a column.
#[derive(Debug, Clone, Copy)]
struct ColumnCaves {
    /// First height kept intact against water and the spawn clearing.
    gallery_roof: i32,
    /// Its surface's height, which caves go by depth under.
    surface: i32,
    /// Under the sea: its caves below the sea's level are flooded.
    wet: bool,
    /// Caves may be carved below the sea's level: under land, with no sea
    /// in the columns next to it, so dry caves and the sea never meet;
    /// under the sea, with it and them [`FLOODED_UNDER`] blocks under.
    deep: bool,
    /// Its top voxel is carved out: a cave's mouth, where nothing grows.
    open: bool,
}

impl Column {
    /// Whether ground whose top is at `top - 1` is bare rock: on a cliff,
    /// or at `rock_line` or higher.
    fn bare(&self, top: i32, rock_line: i32) -> bool {
        self.steep || top >= rock_line
    }

    /// The height of its top, which is what trees grow on: where it's the
    /// top block, not bare rock nor at the edge of a sea at `sea_level` or
    /// under it (the shore).
    fn top_height(&self, sea_level: i32, rock_line: i32) -> Option<i32> {
        let open = self.caves.is_some_and(|caves| caves.open);
        (!open && !self.bare(self.top, rock_line) && self.top > sea_level).then_some(self.top)
    }
}

/// The forests of `features`' trees, each with its biome and its first
/// kind, counted on from the last's. The planet's keep its seed; each
/// biome's have their own, so their trees don't stand in the same cells.
fn forests(seed: u64, height: f32, features: &[&Features]) -> Vec<(Forests, Option<u8>, usize)> {
    let mut first = 0;
    (features.iter().filter_map(|f| f.trees.as_ref()))
        .map(|trees| {
            let seed = seed ^ salt(trees.biome, FORESTS_SALT);
            let forests = (
                Forests::new(seed, height, trees.clone()),
                trees.biome,
                first,
            );
            first += trees.grow.len();
            forests
        })
        .collect()
}

/// Mixed into the seed for each biome's forests.
const FORESTS_SALT: u64 = 0xF0E5_7500_B10E_0001;

/// What's mixed into the seed for a biome's feature, so each biome's
/// are its own whatever the others have: nothing for the planet's.
fn salt(biome: Option<u8>, salt: u64) -> u64 {
    biome.map_or(0, |biome| (biome as u64 + 1).wrapping_mul(salt))
}

/// What's mixed into the seed for the `nth` of a planet's or a biome's
/// covers: nothing for the first. Well mixed itself, as [`hash`] is the
/// same for two seeds a few bits apart, but for a few columns' shift: one
/// cover would lie that far from every other.
fn nth_cover_salt(nth: usize) -> u64 {
    match nth as u64 {
        0 => 0,
        nth => splitmix64(&mut nth.wrapping_mul(NTH_COVER_SALT)),
    }
}

/// A well-mixed number from a seed and a column, the same every time.
fn hash(seed: u64, x: i32, z: i32) -> u64 {
    splitmix64(&mut (seed ^ (x as u32 as u64) << 32 ^ z as u32 as u64))
}

/// Test helpers: a fixed patch of terrain without the streaming.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use defaria_core::{
        content::Content,
        world::{ChunkMap, spawn_chunk},
    };

    /// The patch of world the tests use: 8×4×8 chunks from chunk
    /// `(0, 0, 0)`, 128×64×128 voxels, holding the default terrain's
    /// surface around the camera's start.
    pub const PATCH: IVec3 = IVec3::new(8, 4, 8);
    pub const PATCH_SIZE: IVec3 = IVec3::new(128, 64, 128);

    pub fn patch_chunks() -> impl Iterator<Item = ChunkCoord> {
        (0..PATCH.x).flat_map(|x| {
            (0..PATCH.y)
                .flat_map(move |y| (0..PATCH.z).map(move |z| ChunkCoord(IVec3::new(x, y, z))))
        })
    }

    /// Spawns the patch's chunks from the default terrain.
    pub fn spawn_patch(world: &mut World) {
        world.init_resource::<TerrainSettings>();
        world
            .run_system_cached(
                |mut commands: Commands,
                 mut map: ResMut<ChunkMap>,
                 settings: Res<TerrainSettings>,
                 content: Res<Content>| {
                    let planet = content.planet().expect("a planet to build the patch of");
                    let terrain = Terrain::new(settings.seed, planet);
                    for coord in patch_chunks() {
                        spawn_chunk(&mut commands, &mut map, coord, terrain.chunk(coord), ());
                    }
                },
            )
            .unwrap();
    }
}

/// The offsets of the columns on the square ring `ring` columns out from
/// a column (the column itself for 0), in a fixed order.
fn ring_offsets(ring: i32) -> impl Iterator<Item = IVec2> {
    (-ring..=ring).flat_map(move |x| {
        (-ring..=ring)
            .filter(move |&z| x.abs() == ring || z.abs() == ring)
            .map(move |z| IVec2::new(x, z))
    })
}

#[cfg(test)]
mod tests {
    use super::{
        testing::{PATCH_SIZE, patch_chunks},
        *,
    };
    use bevy::platform::collections::{HashMap, HashSet};

    use bevy::ecs::system::RunSystemOnce;
    use defaria_core::{
        content::{self, block, fixture, grass, sand},
        world::{Voxels, WorldPlugin, split_fluid},
    };
    use testing::spawn_patch;

    #[test]
    fn cache_evicts_only_the_oldest_even_when_two_workers_make_a_column() {
        let cache = Cache::new(2);
        let first = cache.get_or_make(IVec2::ZERO, || 1);
        // Finish a competing build while the outer one is making X.
        let second = cache.get_or_make(IVec2::X, || {
            cache.get_or_make(IVec2::X, || 2);
            3
        });
        assert_eq!(*second, 2);
        assert!(Arc::ptr_eq(
            &first,
            &cache.get_or_make(IVec2::ZERO, || panic!())
        ));
        cache.get_or_make(IVec2::Y, || 4);
        assert!(Arc::ptr_eq(
            &second,
            &cache.get_or_make(IVec2::X, || panic!())
        ));
        assert_eq!(*cache.get_or_make(IVec2::ZERO, || 5), 5);
        assert_eq!(*cache.get_or_make(IVec2::X, || 6), 6);
    }

    fn terrain() -> Terrain {
        terrain_with(TerrainSettings::default())
    }

    fn terrain_with(settings: TerrainSettings) -> Terrain {
        Terrain::new(settings.seed, planet())
    }

    fn planet() -> &'static Planet {
        fixture().planet().unwrap()
    }

    fn sea_level() -> i32 {
        planet().sea.level
    }

    /// Where tree `id` is in the planet's trees.
    fn kind(id: &str) -> usize {
        let grow = &planet().trees.as_ref().unwrap().grow;
        grow.iter().position(|grow| grow.tree.id == id).unwrap()
    }

    /// The voxel columns of the test patch.
    fn columns() -> impl Iterator<Item = (i32, i32)> {
        (0..PATCH_SIZE.x).flat_map(|x| (0..PATCH_SIZE.z).map(move |z| (x, z)))
    }

    /// The terrain carries on in every direction, at negative coordinates
    /// and far away, without seams.
    #[test]
    fn terrain_goes_on_in_every_direction() {
        let terrain = terrain();
        let blocks = terrain.blocks.clone();
        for (x0, z0) in [(-200, -200), (100_000, -3_000), (-64, 50)] {
            let mut heights = Vec::new();
            for x in x0..x0 + 64 {
                let h = terrain.height(x, z0);
                let top = if terrain.is_rock(x, z0) {
                    block("stone")
                } else if h <= sea_level() {
                    sand()
                } else {
                    grass()
                };
                assert_eq!(terrain.voxel(IVec3::new(x, h - 1, z0)), top);
                if top != grass() {
                    let above = terrain.voxel(IVec3::new(x, h, z0));
                    assert_ne!(above, block("tuft"), "a tuft on {top:?} at ({x}, {z0})");
                }
                // Open above the ground, but for trees.
                let above = terrain.voxel(IVec3::new(x, h, z0));
                assert!(!content::fixture().state(above).is_opaque() || is_tree(&blocks, above));
                let sky = terrain.voxel(IVec3::new(x, h.max(sea_level()) + 1, z0));
                assert!(
                    sky.is_air() || is_tree(&blocks, sky),
                    "{sky:?} at ({x}, {z0})"
                );
                if let Some(&last) = heights.last() {
                    let step: i32 = h - last;
                    assert!(step.abs() <= 16, "a wall at ({x}, {z0})");
                }
                heights.push(h);
            }
            assert!(heights.iter().any(|&h| h != heights[0]), "flat near {x0}");
        }
    }

    /// Grass over dirt over stone, or sand at and under the water's edge,
    /// with water up to the sea level, a tuft on some of the grass, and
    /// nothing above but trees.
    #[test]
    fn columns_are_layered_grass_dirt_stone() {
        let terrain = terrain();
        let blocks = terrain.blocks.clone();
        let mut generated = generated(&terrain);
        let (mut tufts, mut grassy, mut ponds, mut trees) = (0, 0, 0, 0);
        let (mut rock, mut ores) = (0, 0);
        for (x, z) in columns() {
            let height = terrain.height(x, z);
            assert!(
                (1..=PATCH_SIZE.y).contains(&height),
                "patch holds the surface"
            );
            let mut at = |y| generated(IVec3::new(x, y, z));
            let shore = height <= sea_level();
            let (top, soil) = if shore {
                (sand(), sand())
            } else {
                (grass(), block("soil"))
            };
            assert_eq!(at(height - 1), top);
            let mut above = height;
            if at(above) == block("tuft") {
                assert!(!shore, "a tuft on the sand at ({x}, {z})");
                tufts += 1;
                above += 1;
            }
            for y in above..sea_level() {
                assert_eq!(at(y), block("water"), "({x}, {y}, {z})");
            }
            ponds += (height < sea_level()) as u32;
            grassy += !shore as u32;
            for y in above.max(sea_level())..height + 100 {
                let there = at(y);
                assert!(
                    there.is_air() || is_tree(&blocks, there),
                    "{there:?} at ({x}, {y}, {z})"
                );
                trees += is_tree(&blocks, there) as u32;
            }
            for y in height - 100..height - 1 {
                let there = at(y);
                if y >= height - 1 - planet().ground.depth {
                    assert_eq!(there, soil, "({x}, {y}, {z}), height {height}");
                } else {
                    // Rock, with ore in it here and there.
                    let content = fixture();
                    assert_eq!(
                        content.block_of(there).id,
                        "fixture:stone",
                        "({x}, {y}, {z})"
                    );
                    ores += (there != block("stone")) as u32;
                    rock += 1;
                }
            }
        }
        // About 8% of the grass has a tuft, and the patch has a pond.
        let share = tufts as f32 / grassy as f32;
        assert!(
            (0.06..0.10).contains(&share),
            "{share} of the grass has tufts"
        );
        assert!(ponds > 0, "no water in the patch");
        assert!(trees > 0, "no trees in the patch");
        // A little of the rock is ore.
        let share = ores as f32 / rock as f32;
        assert!((0.001..0.05).contains(&share), "{share} of the rock is ore");
    }

    /// Tufts grow only on grass: never on the bare rock of mountains and
    /// cliffs, though the hash picks some of those columns too.
    #[test]
    fn tufts_grow_only_on_grass() {
        let terrain = terrain();
        let mut rock = 0;
        for x in 1500..1564 {
            for z in -400..-336 {
                if !terrain.is_rock(x, z) {
                    continue;
                }
                rock += 1;
                let h = terrain.height(x, z);
                assert_ne!(
                    terrain.voxel(IVec3::new(x, h, z)),
                    block("tuft"),
                    "({x}, {z})"
                );
            }
        }
        assert!(rock > 500, "only {rock} rock columns");
    }

    /// Chunks generated whole match the voxels column by column, water and
    /// tufts included, even where a chunk starts right at a tuft.
    #[test]
    fn chunks_match_the_voxels() {
        let terrain = terrain();
        for coord in patch_chunks() {
            let chunk = terrain.chunk(coord);
            for (x, y, z) in Chunk::positions() {
                let local = IVec3::new(x as i32, y as i32, z as i32);
                // Water is the voxel's fluid, in air.
                let voxel = split_fluid(fixture(), terrain.voxel(coord.origin() + local));
                let found = (chunk.at(local), chunk.fluid_at(local));
                assert_eq!(found, voxel, "{local} in {coord:?}");
            }
        }
    }

    /// Around the start, hills, not a flat plane or random spikes: the
    /// height varies a lot over the patch but only a little between
    /// neighbouring columns. (Further out there are mountains: see `shape`.)
    #[test]
    fn terrain_is_hilly_and_smooth() {
        let terrain = terrain();
        let heights: Vec<_> = columns().map(|(x, z)| terrain.height(x, z)).collect();
        let (min, max) = (heights.iter().min().unwrap(), heights.iter().max().unwrap());
        assert!(max - min >= 8, "heights only span {min}..={max}");
        // Both chunk layers have ground in them somewhere, and the peaks
        // aren't clipped flat against the top of the world.
        assert!(*max > CHUNK_SIZE as i32 && *max < PATCH_SIZE.y);
        for (x, z) in columns() {
            let h = terrain.height(x, z);
            for (nx, nz) in [(x + 1, z), (x, z + 1)] {
                let step = (terrain.height(nx, nz) - h).abs();
                assert!(step <= 3, "cliff of {step} at ({x}, {z})");
            }
        }
    }

    /// A chunk column's span says truly where its chunks are all rock and
    /// all air, and isn't far off: the chunks between hold the surface.
    #[test]
    fn spans_bound_what_chunks_hold() {
        // Without the veins, which `deep_chunks_hold_their_veins` checks.
        let mut planet = planet().clone();
        planet.veins.clear();
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        spans_bound_chunks(&terrain, true, &[]);
        // With biomes, deeper soil in the desert: one of its columns too.
        let varied = varied();
        let desert = biome_column(&varied, DESERT);
        spans_bound_chunks(&varied, true, &[desert]);
        // Under each column's soil, its own biome's, however deep.
        let plan = varied.plan(desert);
        let span = varied.span_of(&plan);
        for column in &plan.ground.columns {
            let depth = varied.blocks.ground_of(column.biome).depth;
            assert!(span.surface_below <= column.band.floor() - depth);
        }
        // Overhangs and masses can leave a chunk between all rock.
        spans_bound_chunks(&showcase("fixture:rugged"), false, &[]);
        spans_bound_chunks(&showcase("fixture:masses"), false, &[]);
    }

    /// The terrain of the test mods' `varied` planet, with its biomes,
    /// without its or their veins.
    fn varied() -> Terrain {
        let mut planet = (fixture().planets.iter())
            .find(|p| p.id == "fixture:varied")
            .unwrap()
            .clone();
        planet.veins.clear();
        for biome in &mut planet.biomes.as_mut().unwrap().list {
            biome.features.veins.clear();
        }
        Terrain::new(TerrainSettings::default().seed, &planet)
    }

    /// The `varied` planet's desert, whose soil is deeper than the
    /// planet's.
    const DESERT: u8 = 1;

    /// A chunk column (chunk coordinates) whose middle column is biome
    /// `biome`, on dry land, near the origin.
    fn biome_column(terrain: &Terrain, biome: u8) -> IVec2 {
        let size = CHUNK_SIZE as i32;
        (0..200)
            .flat_map(|r| (-r..=r).map(move |i| IVec2::new(i, r - i.abs())))
            .find(|column| {
                let middle = column * size + size / 2;
                let c = terrain.column_at(middle.x, middle.y);
                c.biome == biome && c.top > terrain.blocks.sea.level + 4 && !c.steep
            })
            .expect("a column of the biome")
    }

    /// Checks `terrain`'s spans, and with `tight` that every chunk between
    /// holds more than rock.
    fn spans_bound_chunks(terrain: &Terrain, tight: bool, more: &[IVec2]) {
        let size = CHUNK_SIZE as i32;
        for &column in [
            IVec2::ZERO,
            IVec2::new(3, -2),
            IVec2::new(-40, 17),
            IVec2::new(-25, 12),
        ]
        .iter()
        .chain(more)
        {
            let span = terrain.span(column);
            assert!(span.full_below < span.empty_above);
            let low = span.full_below.div_euclid(size) - 1;
            let high = span.empty_above.div_euclid(size) + 1;
            for y in low..=high {
                let coord = ChunkCoord(IVec3::new(column.x, y, column.y));
                let chunk = terrain.chunk(coord);
                let origin = y * size;
                if origin + size <= span.full_below {
                    assert_eq!(chunk, Chunk::filled(span.rock), "{coord:?}");
                } else if origin > span.empty_above {
                    assert_eq!(chunk, Chunk::default(), "{coord:?}");
                } else if tight {
                    assert_ne!(chunk, Chunk::filled(span.rock), "{coord:?} in between");
                }
            }
            assert!(high - low < 30, "{span:?}");
        }
    }

    /// The terrain of the test mods' planet `id`, from the default seed.
    fn showcase(id: &str) -> Terrain {
        let planet = fixture().planets.iter().find(|p| p.id == id).unwrap();
        Terrain::new(TerrainSettings::default().seed, planet)
    }

    /// The chunks from `min` to `max` (chunk coordinates, both included).
    fn chunks_in(min: IVec3, max: IVec3) -> impl Iterator<Item = ChunkCoord> {
        (min.x..=max.x).flat_map(move |x| {
            (min.y..=max.y)
                .flat_map(move |y| (min.z..=max.z).map(move |z| ChunkCoord(IVec3::new(x, y, z))))
        })
    }

    /// The same seed always gives the same chunks, whichever order
    /// they're generated in and whatever's been generated before, and
    /// each chunk is what its voxels are worked out alone, column by
    /// column: the 3D noise is the same whichever chunk asks.
    #[test]
    fn the_same_seed_gives_the_same_chunks() {
        for id in ["fixture:rugged", "fixture:masses", "fixture:varied"] {
            let (a, b) = (showcase(id), showcase(id));
            let coords: Vec<_> =
                chunks_in(IVec3::new(-26, 0, 11), IVec3::new(-25, 4, 12)).collect();
            let forwards: Vec<Chunk> = coords.iter().map(|&c| a.chunk(c)).collect();
            let backwards: Vec<Chunk> = coords.iter().rev().map(|&c| b.chunk(c)).collect();
            assert!(forwards.iter().eq(backwards.iter().rev()), "{id}");
            assert!(
                forwards.iter().any(|c| *c != Chunk::default()),
                "{id}: all air"
            );
            for (&coord, chunk) in coords.iter().zip(&forwards).step_by(3) {
                for (x, y, z) in Chunk::positions() {
                    let local = IVec3::new(x as i32, y as i32, z as i32);
                    let voxel = split_fluid(fixture(), a.voxel(coord.origin() + local));
                    assert_eq!(
                        (chunk.at(local), chunk.fluid_at(local)),
                        voxel,
                        "{id}: {local} in {coord:?}"
                    );
                }
            }
        }
    }

    /// What the chunks from `min` to `max` hold: for each height from
    /// `min.y`'s, how many voxels are solid, and how many of those are
    /// over air (an overhang's or floating mass's underside, or a ledge).
    fn solid_by_height(terrain: &Terrain, min: IVec3, max: IVec3) -> Vec<(u32, u32)> {
        let size = CHUNK_SIZE as i32;
        let mut by_height = vec![(0, 0); ((max.y - min.y + 1) * size) as usize];
        for coord in chunks_in(min, max) {
            let chunk = terrain.chunk(coord);
            for (x, y, z) in Chunk::positions() {
                let local = IVec3::new(x as i32, y as i32, z as i32);
                let solid = |at: IVec3| {
                    let state = chunk.at(at);
                    !state.is_air() && terrain.blocks.rank(state) == 3
                };
                let row = &mut by_height[((coord.0.y - min.y) * size + local.y) as usize];
                if solid(local) {
                    row.0 += 1;
                    row.1 += (local.y > 0 && !solid(local - IVec3::Y)) as u32;
                }
            }
        }
        by_height
    }

    /// Each voxel of ground is layered by how deep it is under the air
    /// above it, not under its column's top: on ledges below the top and
    /// under overhangs too. The top (or the shore at the sea's edge), then
    /// `depth` of soil, then rock, and rock where it's bare; the cover only
    /// on what it stands on. Each column by its biome's ground, where it has
    /// one.
    #[test]
    fn layers_go_by_depth_under_the_air_above() {
        let desert = biome_column(&varied(), DESERT);
        let top = varied().column_at(desert.x * 16 + 8, desert.y * 16 + 8).top;
        let desert = IVec3::new(desert.x, (top - 1).div_euclid(16), desert.y);
        for (id, chunks, overhangs) in [
            (
                "fixture:rugged",
                [IVec3::new(-28, 7, 8), IVec3::new(-28, 7, 9)],
                true,
            ),
            (
                "fixture:masses",
                [IVec3::new(0, 4, 0), IVec3::new(1, 5, 0)],
                true,
            ),
            ("fixture:varied", [desert, desert - IVec3::Y], false),
        ] {
            let terrain = if id == "fixture:varied" {
                varied()
            } else {
                showcase(id)
            };
            let blocks = terrain.blocks.clone();
            let sea = blocks.sea.level;
            let (mut biomes, mut deep_soil) = (HashSet::new(), 0);
            let mut at = generated(&terrain);
            let mut solid = |pos: IVec3| {
                let state = at(pos);
                blocks.rank(state) == 3 && state != blocks.sea.fluid
            };
            let (mut lower_tops, mut undersides) = (0, 0);
            for coord in chunks {
                for (x, y, z) in Chunk::positions() {
                    let pos = ChunkCoord(coord).origin() + IVec3::new(x as i32, y as i32, z as i32);
                    let column = terrain.column_at(pos.x, pos.z);
                    let ground = *blocks.ground_of(column.biome);
                    let depth = ground.depth;
                    biomes.insert(column.biome);
                    let state = generated(&terrain)(pos);
                    if !solid(pos) {
                        if blocks.is_cover(state) {
                            let on = generated(&terrain)(pos - IVec3::Y);
                            let stands = (blocks.covers.iter()).any(|(cover, _)| {
                                cover.blocks.contains(&state) && cover.on.contains(&on)
                            });
                            assert!(stands, "{id}: {pos} on {on:?}");
                        }
                        continue;
                    }
                    let run = (1..=depth + 1)
                        .take_while(|&up| solid(pos + IVec3::Y * up))
                        .count() as i32;
                    let top = pos.y + run;
                    let expected = if run > depth || column.bare(top + 1, terrain.rock_line) {
                        ground.rock
                    } else if top < sea {
                        ground.shore
                    } else if run == 0 {
                        ground.top
                    } else {
                        ground.soil
                    };
                    assert_eq!(state, expected, "{id}: {pos}, {run} solid above");
                    deep_soil += (run > blocks.ground.depth && state == ground.soil) as u32;
                    lower_tops += (run == 0 && top + 1 < column.top) as u32;
                    undersides += !solid(pos - IVec3::Y) as u32;
                }
            }
            if overhangs {
                assert!(
                    lower_tops > 20 && undersides > 20,
                    "{id}: {lower_tops} lower tops, {undersides} undersides"
                );
            } else {
                // Soil deeper than the planet's, where the biome says.
                assert!(
                    biomes.contains(&DESERT) && deep_soil > 20,
                    "{id}: {deep_soil}"
                );
            }
        }
    }

    #[test]
    fn local_shelves_feather_back_into_the_original_land() {
        let mut planet = fixture()
            .planets
            .iter()
            .find(|p| p.id == "fixture:pools")
            .unwrap()
            .clone();
        for seed in [11, 23] {
            let terrain = Terrain::new(seed, &planet);
            let shelves = std::mem::take(&mut planet.shape.land_mut().unwrap().shelves);
            let plain = Terrain::new(seed, &planet);
            planet.shape.land_mut().unwrap().shelves = shelves;
            assert_eq!(terrain.height(512, 512), 36);
            assert_eq!(terrain.height(515, 513), 36);
            assert_eq!(terrain.height(542, 512), plain.height(542, 512));
        }
    }

    #[test]
    fn cave_growth_uses_supported_faces_across_chunk_edges() {
        let mut planet = caved();
        let mut growth = fixture()
            .planets
            .iter()
            .find(|p| p.id == "fixture:pools")
            .unwrap()
            .cave_cover
            .unwrap();
        growth.threshold = -1.;
        growth.per_thousand = 1000;
        growth.ceiling = Some(block("glass"));
        planet.cave_cover = Some(growth);
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let mushroom = block("mushroom");
        let glass = block("glass");
        let mut counts = [0; 2];
        for coord in chunks_in(IVec3::new(-1, -3, -1), IVec3::new(1, 0, 1)) {
            let chunk = terrain.chunk(coord);
            for x in 0..CHUNK_SIZE as i32 {
                for z in 0..CHUNK_SIZE as i32 {
                    for (index, y, state, step) in
                        [(0, 0, mushroom, -1), (1, CHUNK_SIZE as i32 - 1, glass, 1)]
                    {
                        let local = IVec3::new(x, y, z);
                        if chunk.at(local) == state {
                            let pos = coord.origin() + local;
                            assert_eq!(terrain.ground_voxel(pos), state);
                            assert!(!terrain.ground_voxel(pos + IVec3::Y * step).is_air());
                            counts[index] += 1;
                        }
                    }
                }
            }
        }
        assert!(counts.iter().all(|n| *n > 0), "{counts:?}");
    }

    /// The fixture planet with the base game's caves.
    pub(super) fn caved() -> Planet {
        let mut planet = planet().clone();
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let land = planet.shape.land_mut().unwrap();
        land.caves = base.planet().unwrap().shape.land().unwrap().caves;
        assert!(land.caves.is_some(), "the base game has caves");
        planet
    }

    /// Caves are carved out of the ground under the surface: dry above the
    /// sea's level, and below it flooded under the sea and dry under land,
    /// with no water ever beside dry air (but the sea's own surface), so
    /// nothing flows when they load. Their floors and walls are the ground
    /// as it was (rock deep down), and nothing grows in them.
    #[test]
    fn caves_are_dry_above_the_sea_and_flooded_only_under_it() {
        let planet = caved();
        let (caves, plain) = (
            Terrain::new(TerrainSettings::default().seed, &planet),
            terrain(),
        );
        let (mut a, mut b) = (generated(&caves), generated(&plain));
        let sea = sea_level();
        let water = block("water");
        let (mut dry, mut flooded, mut dry_below_sea, mut mouths) = (0, 0, 0, 0);
        let tuft = block("tuft");
        // Around the start, and out at sea among islands.
        for (min, max) in [
            (IVec3::new(-64, -80, -64), IVec3::new(63, 40, 63)),
            (IVec3::new(384, -80, 266), IVec3::new(511, 30, 393)),
        ] {
            for x in min.x..=max.x {
                for z in min.z..=max.z {
                    let height = plain.height(x, z);
                    let wet = height <= sea;
                    // A cave's mouth: nothing grows over it (leaves of trees
                    // beside it may reach over).
                    let top = IVec3::new(x, height - 1, z);
                    if a(top) != b(top) && plain.blocks.rank(b(top)) == 3 {
                        mouths += 1;
                        let over = a(top + IVec3::Y);
                        assert!(
                            over != tuft && !plain.blocks.is_log(over),
                            "{over:?} over {top}"
                        );
                    }
                    for y in min.y..=max.y {
                        let pos = IVec3::new(x, y, z);
                        let (now, was) = (a(pos), b(pos));
                        if now == water {
                            // Beside water, nothing but water or ground.
                            for side in
                                [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::NEG_Y]
                            {
                                assert!(!a(pos + side).is_air(), "water beside air at {pos}");
                            }
                            assert!(y == sea - 1 || !a(pos + IVec3::Y).is_air(), "{pos}");
                        }
                        if now == was {
                            continue;
                        }
                        // Trees and tufts that don't grow over a cave's mouth.
                        if plain.blocks.rank(was) < 3 {
                            assert!(y >= plain.height(x, z), "{was:?} gone at {pos}");
                            continue;
                        }
                        // Carved: only out of the ground, only under the surface.
                        assert_ne!(was, water, "the sea carved at {pos}");
                        assert!(y < plain.height(x, z), "carved over the surface at {pos}");
                        if y < sea && wet {
                            assert_eq!(now, water, "a dry cave under the sea at {pos}");
                            assert!(
                                height <= sea - FLOODED_UNDER,
                                "a flooded pit in the shallows at {pos}"
                            );
                            flooded += 1;
                        } else {
                            assert!(now.is_air(), "{now:?} in a cave at {pos}");
                            dry += 1;
                            dry_below_sea += (y < sea) as u32;
                        }
                    }
                }
            }
        }
        assert!(
            dry > 2000 && flooded > 0 && dry_below_sea > 500 && mouths > 20,
            "{dry} dry, {flooded} flooded, {dry_below_sea} dry under the sea's level, {mouths} mouths"
        );
    }

    /// Caves are the same whichever chunk asks, and their spans bound them.
    #[test]
    fn caves_are_whole() {
        let planet = caved();
        let seed = TerrainSettings::default().seed;
        let caves = Terrain::new(seed, &planet);
        for coord in chunks_in(IVec3::new(0, -2, 0), IVec3::new(1, 1, 1)).step_by(2) {
            let chunk = caves.chunk(coord);
            for (x, y, z) in Chunk::positions() {
                let local = IVec3::new(x as i32, y as i32, z as i32);
                let voxel = split_fluid(fixture(), caves.voxel(coord.origin() + local));
                assert_eq!(
                    (chunk.at(local), chunk.fluid_at(local)),
                    voxel,
                    "{local} in {coord:?}"
                );
            }
        }
        let mut no_veins = planet.clone();
        no_veins.veins.clear();
        spans_bound_chunks(&Terrain::new(seed, &no_veins), false, &[]);
        let span = caves.span(IVec2::ZERO);
        assert!(span.full_below < span.surface_below, "{span:?}");
        assert_eq!(span.surface_below, terrain().span(IVec2::ZERO).full_below);
    }

    /// The rugged planet's mountains have overhangs, solid ground over
    /// air over more ground, and sheer cliffs, many blocks between
    /// neighbouring columns, with grass on their ledges.
    #[test]
    fn rugged_land_has_overhangs_and_sheer_cliffs() {
        let terrain = showcase("fixture:rugged");
        let (mut overhangs, mut cliffs, mut ledges) = (0, 0, 0);
        let (min, max) = (IVec2::new(-448, 128), IVec2::new(-321, 255));
        for x in min.x..=max.x {
            for z in min.y..=max.y {
                let top = terrain.height(x, z);
                let east = terrain.height(x + 1, z);
                if (top - east).abs() >= 8 {
                    cliffs += 1;
                    let higher = if top > east { x } else { x + 1 };
                    let ledge = terrain.voxel(IVec3::new(higher, top.max(east) - 1, z));
                    ledges += (ledge == grass()) as u32;
                }
            }
        }
        let heights = solid_by_height(&terrain, IVec3::new(-28, 2, 8), IVec3::new(-21, 12, 15));
        for &(solid, over_air) in &heights {
            if solid > 0 && solid < 128 * 128 {
                overhangs += over_air;
            }
        }
        assert!(
            overhangs >= 200 && cliffs >= 100 && ledges >= 20,
            "{overhangs} overhanging voxels, {cliffs} cliffs, {ledges} grassy ledges"
        );
    }

    /// The masses planet is solid deep down, has masses and arches in the
    /// middle, thinning out upwards (less solid, and more of it over air),
    /// and nothing at all above its last knot.
    #[test]
    fn masses_thin_out_into_floating_land() {
        let terrain = showcase("fixture:masses");
        let (low, high) = (-1, 11);
        let heights = solid_by_height(&terrain, IVec3::new(-4, low, -4), IVec3::new(3, high, 3));
        let all = 128 * 128;
        let at = |y: i32| heights[(y - low * 16) as usize];
        assert_eq!(at(-16).0, all, "solid deep down");
        assert_eq!(at(0).0, all, "solid at the first knot");
        assert_eq!(at(171).0, 0, "air above the last knot");
        let band =
            |from: i32, to: i32| (from..to).fold((0, 0), |(s, o), y| (s + at(y).0, o + at(y).1));
        let (middle, upper) = (band(40, 80), band(100, 140));
        assert!(
            middle.0 > upper.0 && upper.0 > 0,
            "{middle:?} then {upper:?}"
        );
        // Undersides: masses floating, and arches.
        assert!(
            upper.1 * 20 > upper.0 / 10 && middle.1 > 500,
            "{middle:?} then {upper:?}"
        );
    }

    #[test]
    fn sky_all_the_way_up_and_stone_all_the_way_down() {
        let terrain = terrain();
        // By the start, and in the mountains.
        for (x, z) in [(-5, 3), (1576, -352)] {
            for y in [400, 10_000, 1_000_000] {
                assert_eq!(terrain.voxel(IVec3::new(x, y, z)), BlockState::AIR);
                assert_eq!(terrain.voxel(IVec3::new(x, -y, z)), block("stone"));
            }
        }
        for pos in [IVec3::ZERO, IVec3::new(-1, 0, -1), IVec3::new(100, 0, 0)] {
            assert_eq!(terrain.voxel(pos), block("stone"));
        }
        let sky = ChunkCoord(IVec3::new(3, 40, -2));
        let deep = ChunkCoord(IVec3::new(3, -40, -2));
        assert_eq!(terrain.chunk(sky), Chunk::default());
        assert_eq!(terrain.chunk(deep), Chunk::filled(block("stone")));
    }

    /// The camera spawns in open air with clearance above the hills around
    /// it, not inside or skimming the ground.
    #[test]
    fn camera_starts_above_the_ground() {
        use defaria_core::player::START_POSITION;
        let terrain = terrain();
        let start = START_POSITION.as_ivec3();
        assert!((0..PATCH_SIZE.y).contains(&start.y));
        let clearance = 4;
        for dx in -8..=8 {
            for dz in -8..=8 {
                let height = terrain.height(start.x + dx, start.z + dz);
                assert!(
                    height + clearance <= start.y,
                    "hill of {height} near the start"
                );
            }
        }
    }

    /// A mod's soil whose id sorts before the fixture's dirt changes
    /// neither soil's default nor the ground: the terrain names dirt.
    #[test]
    fn a_modded_soil_doesnt_change_the_ground() {
        let (mut mods, errors) = defaria_core::content::load::read_mods(
            &defaria_core::content::assets_dir().join(defaria_core::content::TEST_MODS_DIR),
            defaria_core::content::TEST_MODS_DIR,
        );
        assert!(errors.is_empty(), "{errors:?}");
        mods.push(defaria_core::content::load::ModFiles::new(
            "test-mods/clay",
            r#"{ id: "clay", name: "Clay", dependencies: ["fixture"] }"#,
            &[
                ("images/clay.png", ""),
                (
                    "materials/clay.json5",
                    r##"{ tags: ["soil"], palette: ["#000000", "#ffffff"], hardness: 1, weight: 1 }"##,
                ),
            ],
        ));
        let content = defaria_core::content::Content::from_mods(mods);
        let soil = content.block("fixture:soil").unwrap();
        assert!(soil.state(&[("soil", "clay:clay")]).is_some());
        let dirt = |state: BlockState| {
            content
                .state(state)
                .values
                .contains(&("soil".into(), "fixture:dirt".into()))
        };
        assert!(dirt(soil.default_state()));
        let planet = content.planet().unwrap();
        let blocks = TerrainBlocks::new(planet, None, &[], defaria_core::save::GENERATOR);
        assert!(dirt(blocks.ground.soil) && dirt(blocks.ground.top));
    }

    #[test]
    fn different_seeds_make_different_terrain() {
        let a = terrain();
        let b = terrain_with(TerrainSettings { seed: 1 });
        assert!(columns().any(|(x, z)| a.height(x, z) != b.height(x, z)));
    }

    /// In the mountains, among cliffs and peaks, chunks match the
    /// column-by-column answer voxel for voxel, across their borders and
    /// in the all-air and all-stone shortcuts, and bare-rock columns are
    /// stone right to the top.
    #[test]
    fn mountain_chunks_match_their_columns() {
        let terrain = terrain();
        let (mut rock, mut grassy) = (0, 0);
        // East of the start, where the mountains are cliffs below the rock
        // line.
        for cx in 102..106 {
            for cz in 4..7 {
                let (x0, z0) = (cx * 16, cz * 16);
                let surface = terrain.height(x0 + 8, z0 + 8).div_euclid(16);
                for cy in surface - 1..=surface + 1 {
                    let coord = ChunkCoord(IVec3::new(cx, cy, cz));
                    let chunk = terrain.chunk(coord);
                    for (x, y, z) in Chunk::positions() {
                        let world = coord.origin() + IVec3::new(x as i32, y as i32, z as i32);
                        assert_eq!(chunk.get(x, y, z), terrain.voxel(world), "at {world}");
                    }
                }
                for x in x0..x0 + 16 {
                    for z in z0..z0 + 16 {
                        let top = terrain.voxel(IVec3::new(x, terrain.height(x, z) - 1, z));
                        if terrain.is_rock(x, z) {
                            rock += 1;
                            assert_eq!(top, block("stone"), "at ({x}, {z})");
                        } else {
                            grassy += 1;
                            assert_eq!(top, grass(), "at ({x}, {z})");
                        }
                    }
                }
            }
        }
        assert!(
            rock > 50 && grassy > 50,
            "{rock} rock and {grassy} grass columns"
        );
    }

    #[test]
    fn chunks_hold_their_slice_of_the_world() {
        let terrain = terrain();
        let coord = ChunkCoord(IVec3::new(2, 1, 3));
        let chunk = terrain.chunk(coord);
        for (x, y, z) in [(0, 0, 0), (5, 3, 9), (15, 15, 15)] {
            let world = coord.origin() + IVec3::new(x as i32, y as i32, z as i32);
            assert_eq!(chunk.get(x, y, z), terrain.voxel(world));
        }
    }

    /// Whether a block is any shape's log or leaves.
    fn is_tree(blocks: &TerrainBlocks, state: BlockState) -> bool {
        blocks.is_log(state) || blocks.is_leaves(state)
    }

    /// The voxels of generated chunks, generating each the first time it's
    /// asked for.
    pub(super) fn generated(terrain: &Terrain) -> impl FnMut(IVec3) -> BlockState + '_ {
        let mut chunks = HashMap::<ChunkCoord, Chunk>::new();
        move |pos| {
            let (coord, local) = ChunkCoord::split(pos);
            let chunk = chunks.entry(coord).or_insert_with(|| terrain.chunk(coord));
            // Water is a voxel's fluid, in air: read as the block it was.
            match (chunk.at(local), chunk.fluid_at(local)) {
                (BlockState::AIR, Some(fluid)) => fluid.kind,
                (block, _) => block,
            }
        }
    }

    /// Veins split across chunk borders are whole, and each chunk works
    /// out its share alone: every block of every vein around the start,
    /// generated chunk by chunk, is what it's worked out to be on its own,
    /// the ore wherever the ground was plain stone and the ground
    /// elsewhere; and each starts within its placement's depths.
    #[test]
    fn veins_are_whole_across_chunk_borders() {
        let terrain = terrain();
        let mut at = generated(&terrain);
        let veins = terrain.veins(IVec2::splat(-48), IVec2::splat(47));
        let kinds = terrain.lodes.veins();
        let (mut split, mut ore) = (0, 0);
        let mut of_kind = [0; 2];
        for vein in &veins {
            let placement = &kinds[vein.kind];
            of_kind[vein.kind] += 1;
            let top = terrain.height(vein.start.x, vein.start.z) - 1;
            let (shallow, deep) = placement.depth;
            assert!(
                (shallow..=deep).contains(&(top - vein.start.y)),
                "{vein:?} starts {} under the top",
                top - vein.start.y
            );
            let (small, big) = placement.vein.size;
            assert!((small..=big).contains(&(vein.blocks.len() as i32)));
            let chunks: HashSet<_> = (vein.blocks.iter())
                .map(|&p| ChunkCoord::split(p).0)
                .collect();
            split += (chunks.len() > 1) as u32;
            for &pos in &vein.blocks {
                let there = at(pos);
                assert_eq!(there, terrain.voxel(pos), "{pos} of {vein:?}");
                let ground = terrain.ground_voxel(pos);
                if ground == block("stone") {
                    // This vein's ore, or one placed before it.
                    assert!(
                        kinds.iter().any(|kind| kind.vein.block == there),
                        "{there:?} at {pos}"
                    );
                    ore += 1;
                } else {
                    assert_eq!(there, ground, "{pos}");
                }
            }
        }
        assert!(of_kind.iter().all(|&n| n >= 20), "{of_kind:?} veins");
        assert!(
            split >= 20,
            "only {split} of {} veins cross a border",
            veins.len()
        );
        assert!(ore >= 500, "only {ore} ore");
    }

    /// Count by the blended surface biome that actually picks each tree.
    #[test]
    fn the_base_game_has_a_dense_forest_and_sparse_valley_scrub() {
        let base = content::Content::load(content::MODS_DIR);
        let planet = base.planet().unwrap();
        let terrain = Terrain::new(TerrainSettings::default().seed, planet);
        let regions = &planet.biomes.as_ref().unwrap().list;
        let index = |id| regions.iter().position(|b| b.id == id).unwrap();
        let forest = index("defaria:lush_forest");
        let meadow = index("defaria:glowing_meadow");
        let valley = index("defaria:ancient_valleys");
        let mut ground = vec![0; regions.len()];
        let mut stems = vec![0; regions.len()];
        let mut woods = HashMap::new();
        for x in (-320..320).step_by(16) {
            for z in (-320..320).step_by(16) {
                let column = terrain.column_at(x, z);
                if column
                    .top_height(planet.sea.level, terrain.rock_line)
                    .is_some()
                {
                    ground[column.surface_biome as usize] += 1;
                }
            }
        }
        for tree in terrain.trees(IVec2::splat(-320), IVec2::splat(319)) {
            let region = terrain.column_at(tree.root.x, tree.root.z).surface_biome as usize;
            stems[region] += 1;
            if region == forest {
                *woods
                    .entry(terrain.blocks.trees[tree.kind].id.as_str())
                    .or_insert(0) += 1;
            }
        }
        assert!(!woods.contains_key("defaria:wickwood"), "{woods:?}");
        for id in ["defaria:sailwood", "defaria:hushwood"] {
            assert!(woods[id] > 0, "{woods:?}");
        }
        assert!(stems[valley] > 0 && ground.iter().all(|&n| n > 0));
        for (more, less) in [(forest, meadow), (meadow, valley)] {
            assert!(
                stems[more] * ground[less] > stems[less] * ground[more],
                "{stems:?} trees over {ground:?} samples"
            );
        }
    }
    #[test]
    fn rare_wild_blooms_share_one_roll_and_keep_their_color() {
        use defaria_core::content::{Content, Direction, MODS_DIR, RecipeOutput};
        let base = Content::load(MODS_DIR);
        let planet = base.planet().unwrap();
        let colors = &base
            .block("defaria:cinderbloom")
            .unwrap()
            .properties
            .iter()
            .find(|p| p.name == "color")
            .unwrap()
            .values;
        let mut totals = vec![0; colors.len()];
        let mut by_region = [0; 4];
        let valleys = planet
            .biomes
            .as_ref()
            .unwrap()
            .list
            .iter()
            .position(|b| b.id == "defaria:ancient_valleys")
            .unwrap();
        let mut valley_colors = [0; 3];
        let mut eligible = 0;
        let mut first = std::collections::BTreeMap::new();
        for seed in [TerrainSettings::default().seed, 1, 17, 91] {
            let terrain = Terrain::new(seed, planet);
            let legacy = Terrain::for_generator(seed, planet, 8);
            let bloom_rolls = |t: &Terrain| {
                t.blocks
                    .covers
                    .iter()
                    .filter(|(c, _)| base.block_of(c.blocks[0]).id == "defaria:cinderbloom")
                    .count()
            };
            assert_eq!(bloom_rolls(&terrain), bloom_rolls(&legacy) + 1);
            let mut at = generated(&terrain);
            let mut count = 0;
            // Check real columns, including losses to trees, slope and earlier cover.
            for x in -128..128 {
                for z in -128..128 {
                    let c = terrain.column_at(x, z);
                    if c.steep || c.top <= planet.sea.level {
                        continue;
                    }
                    eligible += 1;
                    let Some(candidate) = c.cover.top else {
                        continue;
                    };
                    if base.block_of(candidate).id != "defaria:cinderbloom" {
                        continue;
                    }
                    let pos = IVec3::new(x, c.top, z);
                    if at(pos) != candidate {
                        continue;
                    }
                    assert!(base.supports(candidate, at(pos - IVec3::Y)));
                    let color = |block| {
                        &base
                            .state(block)
                            .values
                            .iter()
                            .find(|(k, _)| k == "color")
                            .unwrap()
                            .1
                    };
                    let name = color(candidate);
                    if c.surface_biome as usize == valleys {
                        valley_colors[match name.as_str() {
                            "defaria:red" => 0,
                            "defaria:pink" => 1,
                            _ => 2,
                        }] += 1;
                    }
                    if legacy.column_at(x, z).cover.top == Some(candidate) {
                        assert!(matches!(name.as_str(), "defaria:red" | "defaria:pink"));
                        continue;
                    }
                    first.entry(name).or_insert((seed, pos));
                    count += 1;
                    by_region[c.surface_biome as usize] += 1;
                    totals[colors.iter().position(|v| v == name).unwrap()] += 1;
                    let drops = base.roll_drops(candidate, &mut 0);
                    let [(flower, 1)] = drops[..] else {
                        panic!("lost {name}")
                    };
                    let replanted = base.placed(
                        base.item_state(flower).unwrap().block.unwrap(),
                        Direction::Up,
                        Vec3::X,
                    );
                    assert_eq!(color(replanted), name);
                    let recipe = base
                        .recipe(&format!("defaria:bloom[color={name}]"))
                        .unwrap();
                    assert!(recipe.inputs[0].takes(flower));
                    let RecipeOutput::Item(output) = &recipe.outputs[0] else {
                        panic!()
                    };
                    assert_eq!(
                        Some(output.item),
                        base.item("defaria:dye").unwrap().state(&[("color", name)])
                    );
                }
            }
            eprintln!("{seed}: {count} extra blooms");
        }
        eprintln!("{eligible} dry columns, {by_region:?}, {totals:?}, {first:?}");
        let [red, pink, others] = valley_colors;
        eprintln!("valleys: {red} red, {pink} pink, {others} other colors");
        assert!(red > 0 && pink > 0 && red + pink > others);
        assert!(by_region.into_iter().all(|n| n > 0));
        assert!(totals.iter().all(|&n| n > 0 && n * 3000 < eligible));
        assert!(totals.iter().sum::<usize>() * 650 < eligible);
    }

    /// A cover whose feature has `random` properties is in each of their
    /// states about as often, the same ones every time.
    #[test]
    fn covers_are_in_any_of_their_states() {
        let mut planet = (fixture().planets.iter())
            .find(|p| p.id == "fixture:varied")
            .unwrap()
            .clone();
        planet.covers.clear();
        let mut ferns = Vec::new();
        for biome in &mut planet.biomes.as_mut().unwrap().list {
            for cover in &biome.features.covers {
                if cover.blocks.contains(&block("fern")) {
                    ferns.clone_from(&cover.blocks);
                }
            }
        }
        assert_eq!(ferns.len(), 4);
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let again = Terrain::new(TerrainSettings::default().seed, &planet);
        let mut counts = HashMap::<BlockState, usize>::new();
        for column in (-24..24).flat_map(|x| (-24..24).map(move |z| IVec2::new(x, z))) {
            let (ground, same) = (terrain.make_ground(column), again.make_ground(column));
            for (column, same) in ground.columns.iter().zip(&same.columns) {
                assert_eq!(column.cover.top, same.cover.top);
                if let Some(state) = column.cover.top.filter(|state| ferns.contains(state)) {
                    *counts.entry(state).or_default() += 1;
                }
            }
        }
        let total: usize = counts.values().sum();
        assert!(total > 1000, "{total} ferns");
        for state in ferns {
            let share = counts[&state] as f64 / total as f64;
            assert!((0.2..0.3).contains(&share), "{state:?}: {share}");
        }
    }

    /// Even where a tree's crown reaches into a formation, only loose
    /// pieces scattered on the ground are replaceable by tree parts.
    #[test]
    fn rock_that_is_also_cover_keeps_branches_out() {
        let mut planet = fixture()
            .planets
            .iter()
            .find(|p| p.id == "fixture:rocks")
            .unwrap()
            .clone();
        let stone = block("cobblestone");
        planet.covers[0].blocks = vec![stone];
        for placement in &mut planet.rocks {
            placement.rock.block = stone;
        }
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let mut at = generated(&terrain);
        let mut overlaps = 0;
        for x in -8..8 {
            for z in -8..8 {
                let column = IVec2::new(x, z);
                let plan = terrain.plan(column);
                for tree in &plan.trees {
                    for &(pos, part) in &tree.parts {
                        if pos.xz().div_euclid(IVec2::splat(CHUNK_SIZE as i32)) == column
                            && plan.rocks.iter().any(|rock| rock.blocks.contains(&pos))
                        {
                            assert_eq!(at(pos), stone, "{pos}");
                            // Loose, the same block would have given way.
                            let given_way = terrain.blocks.planted(tree.kind, part, stone);
                            overlaps += usize::from(given_way.is_some());
                        }
                    }
                }
            }
        }
        assert!(overlaps > 0, "no tree reaches into a formation");
    }

    #[test]
    fn landmark_clearings_follow_a_start_moved_inland() {
        let planet = fixture()
            .planets
            .iter()
            .find(|p| p.id == "fixture:rugged")
            .unwrap();
        let seed = TerrainSettings::default().seed;
        let terrain = Terrain::new(seed, planet);
        let initial = defaria_core::player::start_pose().0.floor().as_ivec3().xz();
        let dry = terrain
            .nearest_dry(initial, crate::spawn::DRY_REACH)
            .unwrap();
        assert_ne!(dry, initial);
        assert_ne!(dry, IVec2::ZERO);
        assert_eq!(terrain.clearing_center(), dry);
    }

    #[test]
    fn a_desert_column_is_present_in_the_generated_chunks() {
        let terrain = varied();
        let size = IVec2::splat(CHUNK_SIZE as i32);
        let rock = terrain
            .rocks(IVec2::splat(-384), IVec2::splat(383))
            .into_iter()
            .find(|rock| {
                rock.columns
                    .iter()
                    .any(|p| p.div_euclid(size) != rock.base.xz().div_euclid(size))
            })
            .expect("a regional column across chunks");
        assert_eq!(terrain.column_at(rock.base.x, rock.base.z).biome, DESERT);
        let mut at = generated(&terrain);
        for pos in rock.blocks {
            assert_eq!(at(pos), block("stone"), "{pos}");
        }
    }

    /// Compare open basins by dry area. Sample one column per 64-square.
    #[test]
    fn the_valleys_are_the_best_place_to_find_both_open_fluids() {
        let base = content::Content::load(content::MODS_DIR);
        let planet = base.planet().unwrap();
        let terrain = Terrain::new(TerrainSettings::default().seed, planet);
        let regions = &planet.biomes.as_ref().unwrap().list;
        let valley = regions
            .iter()
            .position(|b| b.id == "defaria:ancient_valleys")
            .unwrap();
        let mut dry = vec![0; regions.len()];
        let mut basins = vec![[0, 0]; regions.len()];
        for x in (-736..768).step_by(64) {
            for z in (-736..768).step_by(64) {
                let col = terrain.column_at(x, z);
                if col.top > terrain.blocks.sea.level {
                    dry[col.biome as usize] += 1;
                }
            }
        }
        let min = IVec2::splat(-768);
        for pool in terrain.pools(min, -min - 1) {
            let at = pool.middle;
            if !pool.open || at.xz().cmplt(min).any() || at.xz().cmpge(-min).any() {
                continue;
            }
            let region = terrain.column_at(at.x, at.z).biome;
            let kind = &terrain.ponds.pools()[pool.kind];
            assert!(kind.biome.is_none_or(|b| b == region));
            match kind.pool.id.as_str() {
                "defaria:oil_seep" => basins[region as usize][0] += 1,
                "defaria:lava_pool" => basins[region as usize][1] += 1,
                _ => {}
            }
        }
        assert!(dry.iter().all(|&n| n > 0));
        assert!(basins[valley][0] > basins[valley][1]);
        for i in 0..regions.len() {
            if i != valley {
                for fluid in 0..2 {
                    assert!(
                        basins[valley][fluid] * dry[i] > basins[i][fluid] * dry[valley],
                        "oil and lava {basins:?} over {dry:?} dry samples"
                    );
                }
            }
        }
    }

    /// A dry walk out of the landing area in the new regional terrain. Check chunks as players find them.
    #[test]
    fn the_first_walk_has_a_clear_route_out_of_spawn() {
        let base = content::Content::load(content::MODS_DIR);
        let terrain = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
        let mut block_at = generated(&terrain);
        let start = crate::spawn::Start::on(&terrain)
            .feet
            .floor()
            .as_ivec3()
            .xz();
        let mut seen = HashSet::new();
        seen.insert(start);
        let mut todo = vec![start];
        while let Some(at) = todo.pop() {
            if (at - start).abs().max_element() >= 96 {
                return;
            }
            let height = terrain.top(at.x, at.y);
            for next in [at + IVec2::X, at - IVec2::X, at + IVec2::Y, at - IVec2::Y] {
                if seen.contains(&next) {
                    continue;
                }
                let y = terrain.top(next.x, next.y);
                let feet = IVec3::new(next.x, y, next.y);
                if (height - y).abs() <= 1
                    && !base.state(block_at(feet - IVec3::Y)).collision.is_empty()
                    && [feet, feet + IVec3::Y].into_iter().all(|pos| {
                        let state = base.state(block_at(pos));
                        !state.is_fluid() && state.collision.is_empty()
                    })
                {
                    seen.insert(next);
                    todo.push(next);
                }
            }
        }
        panic!("no walkable route out of {start}");
    }

    /// A structure's biome is checked once at its rotated center. A
    /// competing planet placement wins even in a one-column query.
    #[test]
    fn regional_structures_keep_whole_footprints() {
        let mut planet = fixture()
            .planets
            .iter()
            .find(|p| p.id == "fixture:varied")
            .unwrap()
            .clone();
        let seed = TerrainSettings::default().seed;
        // Turning this rectangular box moves the center two blocks along
        // each axis. On alternating two-block strips it changes sides.
        let regional = planet.biomes.as_mut().unwrap().list[DESERT as usize]
            .features
            .structures
            .as_mut()
            .unwrap();
        regional.place[0].0.structure = Arc::new(fixture().structures["fixture:bent_oak"].clone());
        regional.cell = 32;
        regional.per_thousand = 1000;
        let mut shared = regional.clone();
        let terrain = Terrain::new(seed, &planet);
        let min = IVec2::splat(-512);
        let sites = terrain.structures(min, -min);
        for site in &sites {
            let mid = site.min + site.size / 2;
            assert_eq!(terrain.column_at(mid.x, mid.z).biome, DESERT);
        }
        let in_strip = |x: i32| x.rem_euclid(4) < 2;
        let strips = terrain.settlements[0].reaching(min, -min, |x, _| in_strip(x).then_some(1));
        assert!(strips.iter().any(|site| site.turns % 2 == 1));
        for site in strips {
            assert!(in_strip(site.min.x + site.size.x / 2));
        }
        shared.biome = None;
        shared.cell = 24;
        planet.structures = Some(shared);
        let combined = Terrain::new(seed, &planet);
        let mut kept = 0;
        for site in &sites {
            let low = site.min.xz();
            let high = low + site.size.xz() - 1;
            let overlaps = combined.structures(low, high);
            let found = overlaps.contains(site);
            if found {
                kept += 1;
                assert_eq!(overlaps.len(), 1);
            }
            for corner in [low, high] {
                assert_eq!(combined.structures(corner, corner).contains(site), found);
            }
        }
        assert!(kept > 0 && kept < sites.len(), "{kept} of {}", sites.len());
    }

    /// The base game's pools are there, each kind, but none
    /// near the start, where new players are put.
    #[test]
    fn the_base_game_has_its_pools() {
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        assert!(base.errors.is_empty(), "{:#?}", base.errors);
        let terrain = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
        let start = crate::spawn::Start::on(&terrain)
            .feet
            .floor()
            .as_ivec3()
            .xz();
        let pools = terrain.pools(IVec2::splat(-768), IVec2::splat(767));
        let kinds = terrain.ponds.pools();
        let mut of_kind = vec![0; kinds.len()];
        for pool in &pools {
            of_kind[pool.kind] += 1;
            assert_eq!(pool.open, kinds[pool.kind].depth.is_none());
            let clearing = kinds[pool.kind].clearing;
            for pos in pool.fluid.iter().chain(&pool.air) {
                assert!(pos.xz().as_vec2().length() > clearing as f32, "{pos}");
                assert!(
                    (pos.xz() - start).as_vec2().length() > clearing as f32,
                    "{pos}"
                );
            }
        }
        assert!(of_kind.iter().all(|&n| n > 0), "{of_kind:?}");
    }

    /// Pools are whole across chunk borders and closed: every chunk a
    /// pool reaches works out its share alone, its fluid is the pool's,
    /// and beside or under it is only more of it or the ground (no air,
    /// plant or other fluid), over it below its surface the same, and no
    /// other fluid touches its air either, so nothing flows when it loads.
    /// Pools sunk into the top are open to the sky over their basins,
    /// pockets closed over, some with air, and no tree stands in a basin.
    #[test]
    fn pools_are_closed_and_whole_across_chunk_borders() {
        let counts = assert_pools_closed(&showcase("fixture:pools"), fixture(), 192);
        let (open, pockets, gaps, split) = counts;
        assert!(
            open >= 5 && pockets >= 20 && gaps >= 5 && split >= 5,
            "{counts:?}: open, pockets, pockets with air, split"
        );
    }

    /// The fluid the land is made with stops short of the brim where its
    /// `fill` says so, at its surface alone and all the way across it,
    /// chunk borders included: the sea's, and each pool's, sunk into the
    /// top or a pocket. Full to the brim, the land and its fluids are where
    /// they were.
    #[test]
    fn seas_and_pools_stop_short_of_the_brim() {
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let seed = TerrainSettings::default().seed;
        for (content, id, reach) in [
            (fixture(), "fixture:pools", 64),
            (&base, "defaria:home", 192),
        ] {
            let planet = content.planets.iter().find(|p| p.id == id).unwrap();
            let terrain = Terrain::new(seed, planet);
            let mut brimful = planet.clone();
            brimful.sea.fill = FULL_FLUID;
            let biomes = brimful.biomes.iter_mut().flat_map(|b| &mut b.list);
            for pools in
                (biomes.flat_map(|biome| &mut biome.features.pools)).chain(&mut brimful.pools)
            {
                pools.pool.fill = FULL_FLUID;
            }
            let brimful = Terrain::new(seed, &brimful);
            let sea = planet.sea;
            // Where each pool's fluid tops out, by its voxels at its surface.
            let pools = terrain.pools(IVec2::splat(-reach), IVec2::splat(reach - 1));
            assert_eq!(
                pools,
                brimful.pools(IVec2::splat(-reach), IVec2::splat(reach - 1))
            );
            let fills: HashMap<IVec3, u16> = (pools.iter())
                .flat_map(|pool| {
                    let fill = terrain.ponds.pools()[pool.kind].pool.fill;
                    assert!(fill < FULL_FLUID, "{id}'s pools have a `fill`");
                    let amount = move |pos: &IVec3| match pos.y == pool.surface {
                        true => fill,
                        false => FULL_FLUID,
                    };
                    (pool.fluid.iter()).map(move |pos| (*pos, amount(pos)))
                })
                .collect();
            let mut coords: HashSet<ChunkCoord> =
                fills.keys().map(|&pos| ChunkCoord::split(pos).0).collect();
            // And the shores: the chunks the sea's surface is in.
            let y = (sea.level - 1).div_euclid(CHUNK_SIZE as i32);
            let across = reach / CHUNK_SIZE as i32;
            coords.extend(chunks_in(
                IVec3::new(-across, y, -across),
                IVec3::new(across - 1, y, across - 1),
            ));
            let (mut short, mut shore) = (0, 0);
            for coord in coords {
                let (chunk, before) = (terrain.chunk(coord), brimful.chunk(coord));
                for index in 0..defaria_core::world::CHUNK_VOLUME {
                    let local = Chunk::position_of(index);
                    let pos = coord.origin() + local;
                    assert_eq!(chunk.at(local), before.at(local), "{pos}");
                    let expected = chunk.fluid_at(local).map(|fluid| {
                        let of_the_sea = || match pos.y == sea.level - 1 {
                            true => sea.fill,
                            false => FULL_FLUID,
                        };
                        // (A pool beyond the reach has the rest of its kind's.)
                        let near = pos.xz().abs().max_element() < reach - 16;
                        let amount = match fills.get(&pos) {
                            Some(&fill) => fill,
                            // Gallery basins are below the solid ground,
                            // unlike the sea. They use the same freeboard.
                            None if terrain.galleries.is_some()
                                && pos.y < terrain.column_at(pos.x, pos.z).band.floor()
                                && near =>
                            {
                                sea.fill
                            }
                            None if fluid.kind == sea.fluid => of_the_sea(),
                            None => {
                                assert!(!near, "{pos}: no pool's");
                                fluid.amount
                            }
                        };
                        short += (fluid.amount < FULL_FLUID) as u32;
                        shore += (fluid.kind == sea.fluid && pos.y == sea.level - 1) as u32;
                        VoxelFluid { amount, ..fluid }
                    });
                    assert_eq!(chunk.fluid_at(local), expected, "{pos}");
                    let full = expected.map(|fluid| VoxelFluid::full(fluid.kind));
                    assert_eq!(before.fluid_at(local), full, "{pos}, brimful");
                }
            }
            assert!(
                short > shore && shore > 100,
                "{id}: {short} short, {shore} the sea's"
            );
            assert_eq!(sea.fill, 875);
        }
    }

    /// The base game's pools are closed, lava and oil both, as
    /// [`pools_are_closed_and_whole_across_chunk_borders`] checks.
    #[test]
    fn the_base_game_pools_are_closed() {
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let terrain = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
        let (open, pockets, _, _) = assert_pools_closed(&terrain, &base, 512);
        assert!(open >= 2 && pockets >= 30, "{open} open, {pockets} pockets");
    }

    /// Checks every pool within `reach` of the start is closed (see
    /// [`pools_are_closed_and_whole_across_chunk_borders`]), and counts
    /// those open to the sky, the pockets, the pockets with air and those
    /// split across chunks.
    fn assert_pools_closed(
        terrain: &Terrain,
        content: &defaria_core::content::Content,
        reach: i32,
    ) -> (u32, u32, u32, u32) {
        let mut at = generated(terrain);
        let pools = terrain.pools(IVec2::splat(-reach), IVec2::splat(reach - 1));
        let (mut open, mut pockets, mut gaps, mut split) = (0, 0, 0, 0);
        let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::NEG_Y];
        let dry = |state: BlockState| content.state(state).fluid.is_none();
        for pool in &pools {
            let own = terrain.ponds.pools()[pool.kind].pool.fluid;
            assert!(!pool.fluid.is_empty(), "{:?}", pool.middle);
            let chunks: HashSet<_> = (pool.fluid.iter())
                .map(|&pos| ChunkCoord::split(pos).0)
                .collect();
            split += (chunks.len() > 1) as u32;
            if pool.open {
                open += 1;
            } else {
                pockets += 1;
                gaps += !pool.air.is_empty() as u32;
            }
            let solid = |state: BlockState| terrain.blocks.rank(state) == 3 && dry(state);
            for &pos in &pool.fluid {
                assert_eq!(at(pos), own, "{pos} of the pool at {}", pool.middle);
                for side in sides {
                    let next = at(pos + side);
                    assert!(
                        next == own || solid(next),
                        "{next:?} beside the fluid at {pos}"
                    );
                    if next != own {
                        assert!(!pool.contains(pos + side), "{pos}");
                    }
                }
                // Branches can hang over open water. Below the surface,
                // a gap would let fluid rise to level with the rest.
                let over = at(pos + IVec3::Y);
                assert!(
                    over == own
                        || (over.is_air() || pool.open && is_tree(&terrain.blocks, over))
                            && pos.y == pool.surface
                        || solid(over),
                    "{} over the fluid at {pos}, under the surface at {}",
                    content.block_of(over).id,
                    pool.surface
                );
            }
            for &pos in &pool.air {
                let here = at(pos);
                assert!(
                    here.is_air() || pool.open && is_tree(&terrain.blocks, here),
                    "{here:?} in the air of the pool at {}",
                    pool.middle
                );
                for side in sides.into_iter().chain([IVec3::Y]) {
                    let next = at(pos + side);
                    assert!(next == own || dry(next), "{pos}");
                }
            }
        }
        (open, pockets, gaps, split)
    }

    /// The base game's rock formations are there, every form,
    /// but none near the start.
    #[test]
    fn the_base_game_has_its_rocks() {
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        assert!(base.errors.is_empty(), "{:#?}", base.errors);
        let terrain = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
        let start = crate::spawn::Start::on(&terrain)
            .feet
            .floor()
            .as_ivec3()
            .xz();
        let rocks = terrain.rocks(IVec2::splat(-1024), IVec2::splat(1023));
        let kinds = terrain.outcrops.rocks();
        let regions = &base.planet().unwrap().biomes.as_ref().unwrap().list;
        use content::schema::RockFormDef;
        for (id, form, block) in [
            ("defaria:rock_arch", RockFormDef::Arch, "defaria:stone"),
            (
                "defaria:fossil_stump",
                RockFormDef::Column,
                "defaria:petrified_wood",
            ),
        ] {
            let kind = kinds
                .iter()
                .find(|k| {
                    k.rock.id == id
                        && k.biome
                            .is_some_and(|b| regions[b as usize].id == "defaria:ancient_valleys")
                })
                .unwrap();
            if id == "defaria:fossil_stump" {
                assert_eq!(kind.rock.size, (2, 4));
                assert_eq!(kind.rock.height, (3, 6));
            }
            assert_eq!(kind.rock.form, form);
            assert_eq!(kind.rock.block, base.default_state(block).unwrap());
        }
        let mut of_kind = vec![0; kinds.len()];
        for rock in &rocks {
            of_kind[rock.kind] += 1;
            let kind = &kinds[rock.kind];
            assert!(
                kind.biome
                    .is_none_or(|b| b == terrain.column_at(rock.base.x, rock.base.z).biome)
            );
            let clearing = kind.clearing as f32;
            for column in &rock.columns {
                assert!(column.as_vec2().length() > clearing, "{column}");
                assert!((*column - start).as_vec2().length() > clearing, "{column}");
            }
        }
        assert!(of_kind.iter().all(|&n| n > 0), "{of_kind:?}");
    }

    /// Every chunk column works out the same rock formations as a wide
    /// window does: whether one is left out (in a basin, by a structure,
    /// over the sea or a cave's mouth) never depends on what else is
    /// looked at, so none is cut at a chunk border.
    #[test]
    fn rocks_agree_whatever_window() {
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let terrain = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
        let wide = terrain.rocks(IVec2::splat(-768), IVec2::splat(767));
        for cx in -44..44 {
            for cz in -44..44 {
                let min = IVec2::new(cx, cz) * 16;
                let max = min + 15;
                let reaches = |rock: &&PlacedRock| {
                    (rock.columns.iter()).any(|c| c.cmpge(min).all() && c.cmple(max).all())
                };
                let small = terrain.rocks(min, max);
                let expected: Vec<_> = wide.iter().filter(reaches).collect();
                let found: Vec<_> = small.iter().filter(reaches).collect();
                assert_eq!(found, expected, "at {min}");
            }
        }
    }

    /// No rock formation stands over a cave's mouth, as no tree does.
    #[test]
    fn rocks_stay_off_cave_mouths() {
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let terrain = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
        let rocks = terrain.rocks(IVec2::splat(-768), IVec2::splat(767));
        assert!(rocks.len() >= 200, "{}", rocks.len());
        for rock in &rocks {
            for pos in &rock.blocks {
                if pos.y <= rock.base.y + 1 {
                    let column = terrain.column_at(pos.x, pos.z);
                    assert!(
                        !column.caves.is_some_and(|caves| caves.open),
                        "{pos} over a cave"
                    );
                }
            }
        }
    }

    /// No rock formation rests on a fluid: none is placed in a pool sunk
    /// into the land, nor with a part out over the sea.
    #[test]
    fn rocks_stay_out_of_pools() {
        let base = defaria_core::content::Content::load(defaria_core::content::MODS_DIR);
        let terrain = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
        let (min, max) = (IVec2::splat(-1024), IVec2::splat(1023));
        let basins: Vec<_> = (terrain.pools(min, max).into_iter())
            .filter(|pool| pool.open)
            .collect();
        assert!(basins.len() >= 5, "{} basins", basins.len());
        let fluid: HashSet<IVec3> = basins.iter().flat_map(|pool| pool.fluid.clone()).collect();
        let columns: HashSet<IVec2> = (basins.iter())
            .flat_map(|pool| pool.fluid.iter().chain(&pool.air).map(|pos| pos.xz()))
            .collect();
        let sea = terrain.blocks.sea.level;
        for rock in terrain.rocks(min, max) {
            assert!(
                rock.columns.iter().all(|column| !columns.contains(column)),
                "{} in a basin",
                rock.base
            );
            // Nor on the sea's water, by the shore.
            for pos in &rock.blocks {
                if pos.y <= rock.base.y + 1 {
                    assert!(terrain.top(pos.x, pos.z) > sea, "{pos} over the sea");
                }
            }
            for pos in &rock.blocks {
                assert!(!fluid.contains(&(*pos - IVec3::Y)), "{pos} on a pool");
            }
        }
    }

    /// Rock formations are whole across chunk borders and stand on the
    /// ground: every chunk one reaches works out its share alone, its
    /// voxels are its rock (but where a fluid is), each column of it that
    /// reaches down to the ground has rock or ground under it, and no
    /// tree's trunk stands in any of its columns.
    #[test]
    fn rocks_are_whole_and_stand_on_the_ground() {
        let terrain = showcase("fixture:rocks");
        let stone = block("stone");
        let mut at = generated(&terrain);
        let rocks = terrain.rocks(IVec2::splat(-128), IVec2::splat(127));
        let (mut split, mut tall, mut kept_off) = (0, 0, 0);
        // Trees that would grow out of a formation if they weren't kept
        // off it: the check means something only if there are some.
        let trees = terrain.trees(IVec2::splat(-128), IVec2::splat(127));
        for rock in &rocks {
            kept_off += (trees.iter())
                .filter(|tree| rock.covers(tree.root.x, tree.root.z))
                .count() as u32;
            let chunks: HashSet<_> = (rock.blocks.iter())
                .map(|&pos| ChunkCoord::split(pos).0)
                .collect();
            split += (chunks.len() > 1) as u32;
            tall += (rock.top() - rock.base.y >= 8) as u32;
            let mut lowest = HashMap::<IVec2, i32>::new();
            for &pos in &rock.blocks {
                let here = at(pos);
                assert!(
                    here == stone || fixture().state(here).fluid.is_some(),
                    "{here:?} at {pos}"
                );
                let low = lowest.entry(pos.xz()).or_insert(pos.y);
                *low = (*low).min(pos.y);
            }
            // Under each column's lowest voxel, near the ground, is
            // something solid: the ground, or more rock; and over it no
            // tree's trunk.
            for (column, y) in lowest {
                if y <= rock.base.y + 1 {
                    let under = at(IVec3::new(column.x, y - 1, column.y));
                    assert!(
                        terrain.blocks.rank(under) == 3 && fixture().state(under).fluid.is_none(),
                        "{under:?} under {column} at {y}"
                    );
                }
                for y in rock.base.y - 4..=rock.top() + 16 {
                    let here = at(IVec3::new(column.x, y, column.y));
                    assert!(!terrain.blocks.is_log(here), "a log at {column} {y}");
                }
            }
        }
        assert!(
            rocks.len() >= 30 && split >= 10 && tall >= 5 && kept_off >= 3,
            "{} rocks, {split} split, {tall} tall, {kept_off} trees kept off",
            rocks.len()
        );
    }

    /// A vein goes only where the ground is a block it replaces: one
    /// near the top that replaces the soil leaves the grass, the stone
    /// and the air alone.
    #[test]
    fn veins_replace_only_what_they_name() {
        let mut planet = planet().clone();
        planet.veins.truncate(1);
        let veins = &mut planet.veins[0];
        veins.depth = (0, 4);
        veins.vein.replaces = vec![block("soil")];
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let ore = terrain.lodes.veins()[0].vein.block;
        let mut at = generated(&terrain);
        let (mut in_soil, mut left) = (0, 0);
        for vein in terrain.veins(IVec2::splat(-32), IVec2::splat(31)) {
            for &pos in &vein.blocks {
                let ground = terrain.ground_voxel(pos);
                let there = at(pos);
                if ground == block("soil") {
                    assert_eq!(there, ore, "{pos}");
                    in_soil += 1;
                } else {
                    assert_ne!(there, ore, "{pos}");
                    left += 1;
                }
            }
        }
        assert!(
            in_soil > 50 && left > 50,
            "{in_soil} in the soil, {left} left"
        );
    }

    /// Veins go down under the rock's shortcut: the chunks under the
    /// start, down past the deepest vein, match the voxels worked out
    /// alone, ore and all, and a span is the same with veins or without.
    #[test]
    fn deep_chunks_hold_their_veins() {
        let terrain = terrain();
        let span = terrain.span(IVec2::ZERO);
        let mut planet = planet().clone();
        planet.veins.clear();
        let plain = Terrain::new(TerrainSettings::default().seed, &planet);
        assert_eq!(plain.span(IVec2::ZERO), span);
        let size = CHUNK_SIZE as i32;
        let (mut ore, mut ore_under_rock) = (0, 0);
        for y in -6..2 {
            let coord = ChunkCoord(IVec3::new(0, y, 0));
            let chunk = terrain.chunk(coord);
            for (x, y, z) in Chunk::positions() {
                let local = IVec3::new(x as i32, y as i32, z as i32);
                let pos = coord.origin() + local;
                let voxel = split_fluid(fixture(), terrain.voxel(pos));
                assert_eq!((chunk.at(local), chunk.fluid_at(local)), voxel, "{pos}");
                if voxel.0 != block("stone") && fixture().block_of(voxel.0).id == "fixture:stone" {
                    ore += 1;
                    ore_under_rock += (coord.origin().y + size <= span.full_below) as u32;
                }
            }
        }
        assert!(
            ore_under_rock > 0 && ore > ore_under_rock,
            "{ore} ore, {ore_under_rock} under the rock line"
        );
    }

    /// The veins come from the seed: the same seed puts the same veins
    /// in the same places, and another seed elsewhere.
    #[test]
    fn veins_come_from_the_seed() {
        let (min, max) = (IVec2::splat(-32), IVec2::splat(31));
        let veins = |seed| terrain_with(TerrainSettings { seed }).veins(min, max);
        assert_eq!(veins(7), veins(7));
        assert_ne!(veins(7), veins(8));
        assert!(!veins(7).is_empty());
    }

    /// A planet without `depth` placements has no ore in its rock.
    #[test]
    fn no_veins_without_the_planet_saying() {
        let mut planet = planet().clone();
        planet.veins.clear();
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        assert!(
            terrain
                .veins(IVec2::splat(-64), IVec2::splat(63))
                .is_empty()
        );
        let chunk = terrain.chunk(ChunkCoord(IVec3::new(0, -2, 0)));
        assert_eq!(chunk, Chunk::filled(block("stone")));
    }

    /// A forest, with trees on hills and by ponds, east of the start.
    const FOREST: (IVec2, IVec2) = (IVec2::new(160, 48), IVec2::new(287, 143));

    #[test]
    fn a_tree_with_grass_leaves_does_not_claim_the_ground() {
        let mut terrain = terrain();
        let (kind, pos) = terrain
            .trees(FOREST.0, FOREST.1)
            .into_iter()
            .find_map(|tree| {
                tree.parts
                    .into_iter()
                    .find(|&(pos, part)| {
                        part == Part::Leaves && terrain.ground_voxel(pos) == grass()
                    })
                    .map(|(pos, _)| (tree.kind, pos))
            })
            .unwrap();
        terrain.blocks.trees[kind].leaves = grass();
        terrain.blocks.trees[kind].leaf_states = vec![grass()];
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = terrain.chunk(coord);
        assert_eq!(chunk.at(local), grass());
        assert_eq!(chunk.trees_at(local).count(), 0);
    }

    #[test]
    fn a_generated_tree_keeps_its_origin_across_chunks() {
        let terrain = terrain();
        let mut chunks = HashMap::new();
        let (mut split, mut single, mut shared) = (false, false, false);
        for tree in terrain.trees(FOREST.0, FOREST.1) {
            let owner = tree.stem(&terrain.blocks.trees[tree.kind].id);
            for (pos, part) in tree.parts {
                let (coord, local) = ChunkCoord::split(pos);
                let chunk = chunks.entry(coord).or_insert_with(|| terrain.chunk(coord));
                if part == Part::Leaves && !terrain.blocks.is_leaves(chunk.at(local)) {
                    continue; // A trunk or the ground won this space.
                }
                assert!(
                    chunk.trees_at(local).any(|stem| *stem == owner),
                    "{pos} of {owner:?}"
                );
                if part == Part::Log {
                    split |= coord != ChunkCoord::split(owner.root).0;
                } else if chunk.trees_at(local).count() == 1 {
                    single = true;
                } else {
                    shared = true;
                }
            }
        }
        assert!(
            split && single && shared,
            "split {split}, single {single}, shared {shared}"
        );
    }

    /// Trees split across chunk borders are whole, and each chunk works out
    /// its share alone: every voxel of every tree, generated chunk by chunk,
    /// is exactly what that voxel is worked out on its own (from the trees
    /// around its column), and leaves never take the place of the ground.
    #[test]
    fn trees_are_whole_across_chunk_borders() {
        let terrain = terrain();
        let blocks = terrain.blocks.clone();
        let mut at = generated(&terrain);
        let trees = terrain.trees(FOREST.0, FOREST.1);
        let (mut split, mut own_leaves, mut leaves_by_ground, mut on_tufts) = (0, 0, 0, 0);
        for tree in &trees {
            let root = terrain.column_at(tree.root.x, tree.root.z);
            on_tufts += root.cover.top.is_some() as u32;
            let chunks: HashSet<_> = tree
                .parts
                .iter()
                .map(|&(p, _)| ChunkCoord::split(p).0)
                .collect();
            split += (chunks.len() > 1) as u32;
            for &(pos, part) in &tree.parts {
                let there = at(pos);
                assert_eq!(there, terrain.voxel(pos), "{pos} of {tree:?}");
                if part == Part::Log {
                    assert_eq!(there, blocks.tree_part(tree.kind, part), "{pos}");
                }
                let ground = terrain.ground_voxel(pos);
                if pos.y < terrain.height(pos.x, pos.z) {
                    leaves_by_ground += 1;
                    assert_eq!(there, ground, "leaves in the ground at {pos}");
                } else if blocks.rank(ground) == 0 {
                    // Open air or a tuft: a tree is there, this one or another.
                    assert!(is_tree(&blocks, there), "{there:?} at {pos} of {tree:?}");
                }
                own_leaves +=
                    (part == Part::Leaves && there == blocks.tree_part(tree.kind, part)) as u32;
            }
        }
        assert!(
            split >= 20,
            "only {split} of {} trees cross a border",
            trees.len()
        );
        assert!(own_leaves >= 1000, "only {own_leaves} leaves");
        assert!(
            leaves_by_ground > 0 && on_tufts > 0,
            "{leaves_by_ground} leaves meet the ground, {on_tufts} trunks stand on tufts"
        );
    }

    /// Shaped trees (bent, branching, turned each way) are the same tree
    /// in every chunk they reach, whichever is generated first, and each
    /// chunk knows which of its blocks are whose logs.
    #[test]
    fn shaped_trees_are_whole_whatever_order_chunks_come_in() {
        let terrain = showcase("fixture:trees");
        let (min, max) = (IVec2::splat(-96), IVec2::splat(95));
        let trees = terrain.trees(min, max);
        let coords: HashSet<ChunkCoord> = (trees.iter())
            .flat_map(|tree| tree.parts.iter().map(|(pos, _)| ChunkCoord::split(*pos).0))
            .collect();
        let mut coords: Vec<ChunkCoord> = coords.into_iter().collect();
        coords.sort_by_key(|coord| coord.0.to_array());
        let make = |terrain: &Terrain, coords: &[ChunkCoord]| -> HashMap<ChunkCoord, Chunk> {
            (coords.iter().map(|&coord| (coord, terrain.chunk(coord)))).collect()
        };
        let chunks = make(&terrain, &coords);
        // Backwards, on several threads, with nothing worked out before,
        // by the terrain or the trees' scripts.
        coords.reverse();
        let content = content::Content::load(content::TEST_MODS_DIR);
        let planet = content.planets.iter().find(|p| p.id == "fixture:trees");
        let other = Terrain::new(TerrainSettings::default().seed, planet.unwrap());
        let (make, other) = (&make, &other);
        let again: HashMap<ChunkCoord, Chunk> = std::thread::scope(|scope| {
            let parts: Vec<_> = (coords.chunks(coords.len().div_ceil(4)))
                .map(|part| scope.spawn(move || make(other, part)))
                .collect();
            (parts.into_iter())
                .flat_map(|part| part.join().unwrap())
                .collect()
        });
        assert!(chunks == again);

        let (mut split, mut lying, mut branches, mut short) = (0, 0, 0, 0);
        let mut ways = HashSet::new();
        for tree in &trees {
            let owner = tree.stem(&terrain.blocks.trees[tree.kind].id);
            assert!(owner.is_shaped());
            // Its blocks that are there, and are its own.
            let part_of = |pos: IVec3| {
                let chunk = &chunks[&ChunkCoord::split(pos).0];
                let mut parts = chunk.tree_parts_at(pos);
                parts.find(|(stem, _)| **stem == owner).map(|(_, log)| log)
            };
            if part_of(tree.root).is_none() {
                continue; // A rock formation is there.
            }
            let (logs, held): (Vec<IVec3>, Vec<IVec3>) = (tree.parts.iter())
                .map(|&(pos, _)| pos)
                .filter(|&pos| part_of(pos).is_some())
                .partition(|&pos| part_of(pos) == Some(true));
            let drawn = tree.parts.iter().filter(|(_, part)| part.is_log()).count();
            short += u32::from(logs.len() < drawn);
            for leaf in held {
                let near = |log: &IVec3| content::apart(*log, leaf) <= owner.hold.into();
                assert!(logs.iter().any(near), "{leaf} of {owner:?} would fall");
            }
            let mut across = HashSet::new();
            for &(pos, part) in &tree.parts {
                let (coord, local) = ChunkCoord::split(pos);
                across.insert(coord);
                let chunk = &chunks[&coord];
                assert_eq!(chunk.at(local), terrain.voxel(pos), "{pos} of {owner:?}");
                let mine = (chunk.tree_parts_at(pos)).find(|(stem, _)| **stem == owner);
                if let Some((_, log)) = mine {
                    assert_eq!(log, part.is_log(), "{pos} of {owner:?}");
                    if log {
                        assert_eq!(chunk.at(local), terrain.blocks.tree_part(tree.kind, part));
                        let offset = pos - tree.root;
                        branches += u32::from(offset.xz() != IVec2::ZERO);
                        lying += u32::from(chunk.at(local) != terrain.blocks.trees[0].log);
                        if tree.kind == 0 && offset.y == 3 {
                            ways.insert(offset.xz());
                        }
                    }
                }
            }
            split += u32::from(across.len() > 2);
        }
        assert!(
            split >= 10,
            "{split} of {} trees cross borders",
            trees.len()
        );
        assert!(branches > 200 && lying > 100, "{branches} {lying}");
        assert!(short > 0, "no tree has a branch in a slope");
        // Both kinds: a structure's shape, and a script's.
        assert!((0..2).all(|kind| trees.iter().filter(|tree| tree.kind == kind).count() > 5));
        // Two of the structure's logs are 3 up, each on every side of the trunk.
        assert_eq!(ways.len(), 8);
    }

    /// Trees grow only on grass: never on sand (at or under the water's
    /// edge) or bare rock, though plenty sprout there, in the forest by the
    /// ponds and in the mountains. Every trunk in the generated chunks starts
    /// on grass, where it stands instead of a tuft.
    #[test]
    fn trees_grow_only_on_grass() {
        let terrain = terrain();
        let blocks = terrain.blocks.clone();
        let (mut sand, mut rock, mut grassy) = (0, 0, 0);
        for (min, max) in [FOREST, (IVec2::new(1500, -400), IVec2::new(1900, 100))] {
            // Every tree that would sprout if the ground didn't matter.
            let forests = &terrain.forests[0].0;
            let sprouts = forests.reaching(min, max, |x, z| Some(terrain.height(x, z)));
            let mut expected = Vec::new();
            for sprout in &sprouts {
                let (x, z) = (sprout.root.x, sprout.root.z);
                let (height, bare) = (terrain.height(x, z), terrain.is_rock(x, z));
                sand += (height <= sea_level()) as u32;
                rock += bare as u32;
                if !bare && height > sea_level() {
                    grassy += 1;
                    expected.push(sprout.root);
                }
            }
            let grown: Vec<_> = terrain.trees(min, max).iter().map(|t| t.root).collect();
            assert_eq!(grown, expected);
        }
        assert!(
            sand >= 20 && rock >= 20 && grassy >= 200,
            "{sand} sprouts on sand, {rock} on rock, {grassy} on grass"
        );

        let mut at = generated(&terrain);
        let mut trunks = 0;
        for x in FOREST.0.x..=FOREST.1.x {
            for z in FOREST.0.y..=FOREST.1.y {
                let height = terrain.height(x, z);
                if blocks.is_log(at(IVec3::new(x, height, z))) {
                    trunks += 1;
                    assert_eq!(at(IVec3::new(x, height - 1, z)), grass(), "({x}, {z})");
                }
            }
        }
        assert!(trunks >= 50, "only {trunks} trees");
    }

    /// The player starts in a meadow, with no tree nearby, but with forests
    /// in sight.
    #[test]
    fn the_start_is_a_meadow_near_forests() {
        use defaria_core::player::START_POSITION;
        let terrain = terrain();
        let start = START_POSITION.xz();
        let trees = planet().trees.as_ref().unwrap();
        let (clearing, tree_reach) = (trees.clearing.unwrap().radius, trees.reach());
        let reach = clearing as i32 + tree_reach;
        let near = terrain.trees(start.as_ivec2() - reach, start.as_ivec2() + reach);
        // Leaves reach out diagonally from a trunk at the clearing's edge.
        let leaves = clearing - tree_reach as f32 * std::f32::consts::SQRT_2;
        for tree in near {
            let root = tree.root.xz().as_vec2() + 0.5;
            assert!(root.distance(start) >= clearing, "{tree:?} by the start");
            for &(pos, _) in &tree.parts {
                let distance = (pos.xz().as_vec2() + 0.5).distance(start);
                assert!(distance >= leaves, "{pos} of {tree:?}");
            }
        }
        let around = terrain.trees(start.as_ivec2() - 160, start.as_ivec2() + 160);
        assert!(
            around.len() >= 150,
            "only {} trees around the start",
            around.len()
        );
    }

    /// Forests, clearings and a tree here and there between them: squares
    /// of the land hold very different numbers of trees, as the forest
    /// noise says (on grass everywhere, so lakes don't count as clearings).
    #[test]
    fn forests_and_clearings() {
        let terrain = terrain();
        let counts: Vec<usize> = (0..12)
            .flat_map(|i| (0..12).map(move |j| IVec2::new(i * 64 - 2000, j * 64 + 700)))
            .map(|corner| {
                let forests = &terrain.forests[0].0;
                let trees = forests.reaching(corner, corner + 47, |_, _| Some(30));
                trees.len()
            })
            .collect();
        let forests = counts.iter().filter(|&&n| n >= 30).count();
        let clearings = counts.iter().filter(|&&n| n == 0).count();
        let sparse = counts.iter().filter(|&&n| (1..=8).contains(&n)).count();
        assert!(
            forests >= 10 && clearings >= 10 && sparse >= 10,
            "{counts:?}"
        );
    }

    /// Conifers lean to higher ground than slender trees.
    #[test]
    fn conifers_grow_higher_up() {
        let terrain = terrain();
        let trees = terrain.trees(IVec2::splat(-1500), IVec2::splat(1500));
        let mean = |id| {
            let heights: Vec<_> = trees
                .iter()
                .filter(|t| t.kind == kind(id))
                .map(|t| t.root.y)
                .collect();
            heights.iter().sum::<i32>() as f32 / heights.len() as f32
        };
        let (conifer, slender) = (mean("fixture:spruce"), mean("fixture:birch"));
        assert!(
            conifer > slender + 5.0,
            "conifers at {conifer}, slender trees at {slender}"
        );
    }

    /// Every tree grows somewhere, of the log and leaves its feature
    /// gives it.
    #[test]
    fn every_tree_grows() {
        let terrain = terrain();
        let content = fixture();
        let blocks = terrain.blocks.clone();
        let trees = terrain.trees(IVec2::splat(-1500), IVec2::splat(1500));
        for wood in ["fixture:oak", "fixture:birch", "fixture:spruce"] {
            let kind = kind(wood);
            let n = trees.iter().filter(|t| t.kind == kind).count();
            assert!(n * 10 >= trees.len(), "{n} {wood} of {}", trees.len());
            for (part, id) in [(Part::Log, "fixture:log"), (Part::Leaves, "fixture:leaves")] {
                let state = content.state(blocks.tree_part(kind, part));
                assert_eq!(content.blocks[state.block].id, id);
                let material = ("wood".to_string(), wood.to_string());
                assert!(
                    state.values.contains(&material),
                    "{wood} {part:?}: {state:?}"
                );
            }
            let log = content.state(blocks.tree_part(kind, Part::Log));
            assert!(log.values.contains(&("axis".into(), "y".into())), "{log:?}");
        }
    }

    #[test]
    fn voxels_are_read_and_written_by_world_position() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .add_plugins(WorldPlugin);
        spawn_patch(app.world_mut());
        let terrain = Terrain::new(TerrainSettings::default().seed, planet());
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                for pos in [IVec3::new(5, 3, 70), IVec3::new(127, 0, 0)] {
                    assert_eq!(voxels.get(pos), Some(terrain.voxel(pos)));
                }
                // Outside the loaded chunks there's nothing to read or write.
                for pos in [IVec3::new(-1, 0, 0), IVec3::new(0, PATCH_SIZE.y, 0)] {
                    assert_eq!(voxels.get(pos), None);
                    assert!(!voxels.set(pos, block("stone")));
                }
                let pos = IVec3::new(20, 40, 33);
                assert!(voxels.set(pos, block("planks")));
                assert_eq!(voxels.get(pos), Some(block("planks")));
            })
            .unwrap();
    }

    /// A hash of every voxel (block and fluid, by name) of the chunks from
    /// `min` to `max`, both included: FNV-1a, so it's the same on every
    /// platform and toolchain.
    fn chunks_hash(terrain: &Terrain, min: IVec3, max: IVec3) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut add_bytes = |bytes: &[u8]| {
            for &byte in bytes {
                hash = (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
            }
        };
        // States by name, so renumbering the mods' blocks changes nothing.
        let content = fixture();
        let name = |state: BlockState| {
            let state = content.state(state);
            defaria_core::content::StateName::new(
                &content.blocks[state.block].id,
                state.values.iter().cloned(),
            )
            .to_string()
        };
        let mut add = |value: u32| add_bytes(&value.to_le_bytes());
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let chunk = terrain.chunk(ChunkCoord(IVec3::new(x, y, z)));
                    for (x, y, z) in Chunk::positions() {
                        let local = IVec3::new(x as i32, y as i32, z as i32);
                        let fluid = chunk.fluid_at(local);
                        let kind = fluid.map_or(String::new(), |fluid| name(fluid.kind));
                        let block = name(chunk.at(local));
                        let mut add_text = |text: &str| {
                            for byte in text.bytes().chain([0]) {
                                add(byte as u32);
                            }
                        };
                        add_text(&block);
                        add_text(&kind);
                        add(fluid.map_or(0, |fluid| fluid.amount as u32));
                    }
                }
            }
        }
        hash
    }

    /// The fixture planet generates exactly what it did when its numbers
    /// were the generator's constants (checked then against that
    /// generator): the start, the mountains east of it and a forest. A
    /// change to how planets are generated changes these; update them only
    /// when that's meant.
    #[test]
    fn the_fixture_planet_generates_as_it_always_has() {
        let mut planet = planet().clone();
        planet.veins.clear();
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let regions = [
            (IVec3::new(-12, -1, -12), IVec3::new(11, 3, 11)),
            (IVec3::new(95, 0, 0), IVec3::new(109, 13, 9)),
            (IVec3::new(-140, -3, 40), IVec3::new(-126, 5, 51)),
        ];
        let hashes = regions.map(|(min, max)| chunks_hash(&terrain, min, max));
        assert_eq!(
            hashes.map(|hash| format!("{hash:016x}")),
            ["4b40750d77752ae6", "bbd9e396f1ce205e", "10dd329653a96cee"]
        );
    }

    /// No two covers of a planet and its biomes lie a fixed way from each
    /// other, as they would if what's mixed into the seed for them differed
    /// by few enough columns.
    #[test]
    fn covers_lie_apart_from_each_other() {
        let salts: Vec<u64> = (std::iter::once(None).chain((0..16).map(Some)))
            .flat_map(|biome| (0..16).map(move |nth| salt(biome, COVER_SALT) ^ nth_cover_salt(nth)))
            .collect();
        for (i, a) in salts.iter().enumerate() {
            for b in &salts[..i] {
                let (x, z) = ((a ^ b) >> 32, (a ^ b) & u32::MAX as u64);
                assert!(x.max(z) > 1 << 16, "{a:016x} and {b:016x}");
            }
        }
        // And so they roll: a rare cover is no likelier near a common one.
        let rolls = |nth, x, z| hash(7 ^ salt(Some(0), COVER_SALT) ^ nth_cover_salt(nth), x, z);
        let common = |x, z| hash(7, x, z) % 1000 < 80;
        let rare: Vec<(i32, i32)> = (0..200)
            .flat_map(|x| (0..200).map(move |z| (x, z)))
            .filter(|&(x, z)| rolls(1, x, z) % 1000 < 10)
            .collect();
        assert!((300..500).contains(&rare.len()), "{}", rare.len());
        for step in 0..8 {
            let near = rare.iter().filter(|(x, z)| common(*x, z ^ step)).count();
            assert!(near * 5 < rare.len(), "{near} at {step}");
        }
    }

    /// A planet's covers each roll their own chance, on the ground each
    /// stands on: a second leaves the first where it was, and one that
    /// stands on anything is on the shore and bare rock too.
    #[test]
    fn covers_grow_on_what_they_stand_on() {
        let mut planet = planet().clone();
        let ground = planet.ground;
        planet.covers.push(Cover {
            blocks: vec![block("mushroom")],
            kinds: Vec::new(),
            on: vec![ground.top, ground.shore, ground.rock],
            top_only: false,
            since_generator: 0,
            per_thousand: 100,
            biome: None,
        });
        let seed = TerrainSettings::default().seed;
        let (one, two) = (terrain(), Terrain::new(seed, &planet));
        // One for the top alone leaves the rest be, though it could stand
        // there (as on a planet where another biome's top is this shore).
        planet.covers.last_mut().unwrap().top_only = true;
        let tops = Terrain::new(seed, &planet);
        let mut mushrooms = [0; 3];
        for (x, z) in (0..200).flat_map(|x| (0..200).map(move |z| (x * 13, z * 13))) {
            let column = two.column_at(x, z);
            let pos = IVec3::new(x, column.top, z);
            let (was, is) = (one.ground_voxel(pos), two.ground_voxel(pos));
            if is == was {
                continue;
            }
            assert_eq!((was, is), (BlockState::AIR, block("mushroom")), "{pos}");
            assert!(!column.steep, "{pos}");
            let under = two.ground_voxel(pos - IVec3::Y);
            let on = [ground.top, ground.shore, ground.rock];
            mushrooms[on.iter().position(|&on| on == under).unwrap()] += 1;
            let on_top = tops.ground_voxel(pos) == block("mushroom");
            assert_eq!(on_top, under == ground.top, "{pos}");
        }
        // About a tenth of the columns that are neither sea, cliff nor tuft.
        assert!((2000..3000).contains(&mushrooms[0]), "{mushrooms:?}");
        assert!(mushrooms[1] > 5 && mushrooms[2] > 5, "{mushrooms:?}");
    }

    /// What's scattered by the trees goes by the same pick as they do, each
    /// kind only in its range, as often as if it were one thing; and
    /// nothing goes where no range holds the pick.
    #[test]
    fn covers_follow_the_trees_they_lie_among() {
        let content = fixture();
        let planet = content.planets.iter().find(|p| p.id == "fixture:trees");
        let mut planet = planet.unwrap().clone();
        let seed = TerrainSettings::default().seed;
        let both = Terrain::new(seed, &planet);
        let single = {
            let mut planet = planet.clone();
            planet.covers[0].kinds.clear();
            planet.covers[0].blocks = vec![block("tuft")];
            Terrain::new(seed, &planet)
        };
        planet.covers[0].kinds.truncate(1);
        let tufts = Terrain::new(seed, &planet);
        let (forests, ..) = &both.forests[0];
        let mut seen = [0; 2];
        for (x, z) in (0..200).flat_map(|x| (0..200).map(move |z| (x * 7, z * 7))) {
            let top = both.column_at(x, z).top;
            let pos = IVec3::new(x, top, z);
            let is = both.ground_voxel(pos);
            let covered = single.ground_voxel(pos) == block("tuft");
            // Ferns face any way.
            let is_fern = !is.is_air() && content.block_of(is).id == "fixture:fern";
            assert_eq!(is == block("tuft") || is_fern, covered, "{pos}");
            if !covered {
                continue;
            }
            let fern = forests.pick(x, z, top) >= 0.0;
            assert_eq!(is_fern, fern, "{pos}");
            seen[usize::from(fern)] += 1;
            let alone = if fern { BlockState::AIR } else { block("tuft") };
            assert_eq!(tufts.ground_voxel(pos), alone, "{pos}");
        }
        assert!(seen.iter().all(|&n| n > 200), "{seen:?}");
    }

    /// A planet without trees, cover or a calm middle generates, with
    /// none of them; and one whose trees no pick reaches grows none.
    #[test]
    fn a_planet_can_leave_out_trees_cover_and_calm() {
        let mut planet = planet().clone();
        planet.covers.clear();
        planet.shape.land_mut().unwrap().calm = None;
        let mut picky = planet.clone();
        planet.trees = None;
        let trees = picky.trees.as_mut().unwrap();
        trees.strays = 0;
        trees.clearing = None;
        for grow in &mut trees.grow {
            (grow.from, grow.to) = (10.0, 11.0);
        }
        for planet in [planet, picky] {
            let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
            let blocks = terrain.blocks.clone();
            assert!(terrain.trees(FOREST.0, FOREST.1).is_empty());
            for coord in patch_chunks() {
                let chunk = terrain.chunk(coord);
                for (x, y, z) in Chunk::positions() {
                    let state = chunk.get(x, y, z);
                    assert!(!is_tree(&blocks, state) && state != block("tuft"));
                }
            }
        }
    }

    /// A planet's curves can carry the ground far past its knots; it's
    /// kept within four times the furthest a planet's numbers go, so
    /// trees and chunks on it never overflow.
    #[test]
    fn the_ground_stays_within_bounds_on_extreme_curves() {
        use defaria_core::content::{Knot, MAX_HEIGHT};
        let mut planet = planet().clone();
        let knot = |x, slope| Knot { x, y: 0.0, slope };
        let land = planet.shape.land_mut().unwrap();
        land.calm = None;
        land.continental_height =
            vec![knot(-MAX_HEIGHT, MAX_HEIGHT), knot(MAX_HEIGHT, -MAX_HEIGHT)];
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let limit = (4.0 * MAX_HEIGHT) as i32;
        let heights: Vec<i32> = (0..64).map(|x| terrain.height(x * 37, 0)).collect();
        assert!(heights.iter().all(|h| h.abs() <= limit), "{heights:?}");
        assert!(
            heights.contains(&limit) || heights.contains(&-limit),
            "{heights:?}"
        );
        for x in 0..4 {
            let top = terrain.height(x * 16, 0).div_euclid(16);
            for y in [top - 1, top, top + 1] {
                terrain.chunk(ChunkCoord(IVec3::new(x, y, 0)));
            }
        }
        terrain.trees(IVec2::ZERO, IVec2::splat(64));
    }

    /// A planet with `structure` in every cell of 32 blocks where the
    /// ground is the top, `sink` layers into it.
    fn planet_of(structure: defaria_core::content::Structure, sink: i32) -> Planet {
        use defaria_core::content::{StructureFeature, Structures};
        let mut planet = planet().clone();
        let feature = StructureFeature {
            id: "test:feature".into(),
            structure: std::sync::Arc::new(structure),
            sink,
            corner_tolerance: None,
            turn: true,
        };
        planet.structures = Some(Structures {
            biome: None,
            cell: 32,
            per_thousand: 1000,
            place: vec![(feature, 1)],
        });
        planet
    }

    #[test]
    fn fixed_site_reserves_the_whole_overlapping_hut() {
        let mut planet = planet_of(fixture().structure("fixture:hut").unwrap().clone(), 1);
        let seed = TerrainSettings::default().seed;
        let terrain = Terrain::new(seed, &planet);
        let huts = terrain.structures(IVec2::splat(-64), IVec2::splat(63));
        let hut = &huts[0];
        let corner = hut.min.xz();
        assert!(terrain.structures(corner, corner).contains(hut));
        // Overlap only the opposite corner. A query that cannot see the
        // cistern still has to reject the entire random structure.
        let far = hut.min + hut.size - IVec3::ONE;
        planet.sites.push((
            far,
            std::sync::Arc::new(fixture().structure("fixture:cistern").unwrap().clone()),
        ));
        let reserved = Terrain::new(seed, &planet);
        assert!(reserved.structures(corner, corner).is_empty());
        assert_eq!(reserved.structures(far.xz(), far.xz()).len(), 1);
    }

    #[test]
    fn fixed_site_crosses_chunks_and_keeps_its_fluid() {
        let planet = fixture()
            .planets
            .iter()
            .find(|p| p.id == "fixture:masses")
            .unwrap();
        for seed in [0, 71] {
            let terrain = Terrain::new(seed, planet);
            let (min, site) = &planet.sites[0];
            for &(offset, state) in &site.blocks {
                let (coord, local) = ChunkCoord::split(*min + offset);
                let chunk = terrain.chunk(coord);
                if state == block("water") {
                    assert_eq!(chunk.at(local), BlockState::AIR);
                    assert_eq!(chunk.fluid_at(local), VoxelFluid::of(state, FULL_FLUID));
                } else {
                    assert_eq!(chunk.at(local), state);
                    assert!(chunk.fluid_at(local).is_none());
                }
            }
        }
    }

    /// Huts stand on the ground, a layer sunk into it, wholly inside
    /// their cells; each chunk a hut reaches has exactly its blocks,
    /// whichever chunk is generated, and its block entity's data at its
    /// turned place. The same seed puts them in the same places.
    #[test]
    fn structures_stand_on_the_ground_across_chunks() {
        use defaria_core::block_entity::BlockEntityData;
        let mut hut = fixture().structure("fixture:hut").unwrap().clone();
        let crate_data = BlockEntityData {
            kind: "fixture:crate".into(),
            parts: default(),
        };
        hut.block_entities = vec![(IVec3::new(2, 1, 2), crate_data.clone())];
        let planet = planet_of(hut.clone(), 1);
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let huts = terrain.structures(IVec2::new(-64, -64), IVec2::new(63, 63));
        assert!(huts.len() >= 4, "{}", huts.len());
        let again = Terrain::new(TerrainSettings::default().seed, &planet);
        assert_eq!(
            again.structures(IVec2::new(-64, -64), IVec2::new(63, 63)),
            huts
        );
        assert!(
            huts.iter()
                .map(|placed| placed.turns)
                .collect::<HashSet<_>>()
                .len()
                > 1,
            "turned different ways"
        );
        for placed in &huts {
            let blocks: Vec<(IVec3, BlockState)> = placed.blocks().collect();
            assert_eq!(blocks.len(), hut.blocks.len());
            // In one cell.
            let cells: HashSet<IVec2> = blocks
                .iter()
                .map(|(pos, _)| pos.xz().div_euclid(IVec2::splat(32)))
                .collect();
            assert_eq!(cells.len(), 1);
            // Its floor a layer into the ground at its middle.
            let middle = placed.min + placed.size / 2;
            assert_eq!(placed.min.y, terrain.height(middle.x, middle.z) - 1);
            // Every block in whichever chunk has it.
            let mut chunks: HashMap<ChunkCoord, Chunk> = HashMap::new();
            for &(pos, state) in &blocks {
                let (coord, local) = ChunkCoord::split(pos);
                let chunk = chunks.entry(coord).or_insert_with(|| terrain.chunk(coord));
                assert_eq!(chunk.at(local), state, "{pos}");
                assert!(chunk.fluid_at(local).is_none());
            }
            let crate_at = placed.min + hut.turned_pos(IVec3::new(2, 1, 2), placed.turns);
            let (coord, local) = ChunkCoord::split(crate_at);
            assert_eq!(chunks[&coord].block_entity_at(local), Some(&crate_data));
        }
    }

    /// A structure sunk deep reaches the all-rock chunks below the
    /// ground, which are otherwise filled without looking at voxels.
    #[test]
    fn deep_structures_reach_the_rock_below() {
        let pillar_block = block("glass");
        let mut pillar = fixture().structure("fixture:hut").unwrap().clone();
        pillar.size = IVec3::new(1, 48, 1);
        pillar.blocks = (0..48)
            .map(|y| (IVec3::new(0, y, 0), pillar_block))
            .collect();
        pillar.block_entities.clear();
        pillar.turned = std::array::from_fn(|_| pillar.blocks.clone());
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet_of(pillar, 47));
        let pillars = terrain.structures(IVec2::new(-64, -64), IVec2::new(63, 63));
        assert!(!pillars.is_empty());
        for placed in &pillars {
            let (coord, local) = ChunkCoord::split(placed.min);
            assert_eq!(
                terrain.chunk(coord).at(local),
                pillar_block,
                "{}",
                placed.min
            );
        }
    }

    /// Without `structures`, the fixture's terrain has none.
    #[test]
    fn no_structures_without_the_planet_saying() {
        assert!(
            terrain()
                .structures(IVec2::splat(-200), IVec2::splat(200))
                .is_empty()
        );
    }
}
