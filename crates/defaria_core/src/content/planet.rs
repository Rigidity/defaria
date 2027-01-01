//! Planets as content: `planets/<name>.json5`, a world the engine's
//! terrain generator builds (the blocks of its ground and seas, the shape
//! of its land, where its trees grow) and its sky (see "Planets" in
//! `docs/modding.md`). The generator is the server's `worldgen`; the
//! client draws the sky.
//!
//! A world names the planet it's on, the first one loaded until it does
//! ([`Content::planet`]).

use std::{ops::Range, sync::Arc};

use bevy::prelude::*;

use super::{
    BlockState, Content, FULL_FLUID, Structure, block_state,
    climate::{Calendar, Climate, bake_calendar, bake_climate},
    feature::{Feature, Pool, Rock, StructureFeature, Tree, Vein, bake_fill},
    player::PlayerRules,
    qualify,
    schema::{
        BiomeDef, CavesDef, CellsDef, DepthPlacementDef, FeatureChoiceDef, GrowDef, KnotDef,
        LandDef, MassesDef, MendingDef, MusicDef, PlacedFeatureDef, PlacementDef, PlanetBiomesDef,
        PlanetDef, PoolsPlacementDef, RingDef, RocksPlacementDef, ShapeDef, SpaceDef, StateDef,
        StructuresPlacementDef, SurfaceDef,
    },
    sky::{Sky, bake_sky},
    title_case,
};
use crate::mending::{Mending, ticks};

/// The most layers a noise may have.
pub const MAX_OCTAVES: u32 = 8;
/// The furthest from 0 a planet's heights, levels, curves' numbers and
/// sizes may be, in blocks: far beyond any land worth generating, and
/// small enough that adding a few of them never overflows.
pub const MAX_HEIGHT: f32 = 1_048_576.0;
/// The most blocks of soil under the top.
pub const MAX_DEPTH: u32 = 1024;
/// The largest a cell trees grow in may be, in blocks.
pub const MAX_CELL: i32 = 64;
/// The largest a cell structures stand in may be, in blocks.
pub const MAX_STRUCTURE_CELL: i32 = 1024;
/// The deepest a `depth` placement may reach under the ground.
pub const MAX_VEIN_DEPTH: i32 = 4096;
/// The smallest and largest a cell veins are placed in may be, in
/// blocks.
pub const VEIN_CELL: (i32, i32) = (4, 256);
/// The most veins a cell may have.
pub const MAX_VEINS_PER_CELL: f32 = 64.0;
/// The most blocks `land`'s overhangs may move the ground in or out.
pub const MAX_OVERHANG: f32 = 256.0;
/// The tallest a step of `land`'s cliffs may be, in blocks.
pub const MAX_STEP: f32 = 1024.0;
/// The most blocks apart a `masses` shape's first and last knots may be:
/// the generator looks down that far for the top of the land.
pub const MAX_MASSES_SPAN: f32 = 4096.0;
/// The most biomes a planet may have.
pub const MAX_BIOMES: usize = 255;
/// The most a biome may multiply the land's hills or ruggedness by.
pub const MAX_FACTOR: f32 = 16.0;
/// The most climate noises a planet may have of its own.
pub const MAX_CLIMATE: usize = 8;
/// The furthest a planet's biomes may blend, in the climate.
pub const MAX_BLEND: f32 = 4.0;
/// The climate every `land` planet has, from its own noise, before the
/// planet's own: how far inland and high the land is (its continents),
/// and how worn smooth it is (its erosion).
pub const LAND_CLIMATE: [&str; 4] = ["inland", "smooth", "elevation", "rugged"];
/// The deepest caves may reach under the surface, in blocks.
pub const MAX_CAVE_DEPTH: u32 = 1024;
/// The most a 3D noise may be squashed, or stretched (its inverse).
pub const MAX_SQUASH: f32 = 64.0;

/// The weakest and strongest a planet's gravity may be: a jump goes about
/// ten times as high, and takes ten times as long, with the least, and
/// goes a quarter as high with the most.
pub const GRAVITY: (f32, f32) = (0.1, 4.0);

pub type Galleries = super::schema::GalleriesDef<BlockState>;

// The generator and the slope limits below must agree on the shortest
// possible run and the largest rise between jittered junctions.
impl Galleries {
    pub const HORIZONTAL_JITTER: i32 = 10;
    pub const VERTICAL_JITTER: i32 = 4;
    pub const EXIT_LANDING: f32 = 0.20;
    pub const EXIT_GRADE: f32 = 1. - Self::EXIT_LANDING;
    pub const PATH_LANDING: f32 = 0.13;
    pub const PATH_GRADE: f32 = 1. - 2. * Self::PATH_LANDING;
}

/// A planet, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Planet {
    pub galleries: Option<Galleries>,
    pub cave_cover: Option<CaveCover>,
    pub sites: Vec<(IVec3, Arc<Structure>)>,
    pub respawn_refuge: bool,
    pub id: String,
    /// What players see it called.
    pub name: String,
    /// Where it is for ships, if they come and go.
    pub space: Option<Space>,
    /// The kit new players start with here, by id (in
    /// [`Content::kits`]).
    pub kit: Option<String>,
    /// The gravestone put where a survival player dies here.
    pub grave: Option<BlockState>,
    /// What the engine's gravity is multiplied by here.
    pub gravity: f32,
    /// The rules players play by here, by id (in [`Content::players`]).
    pub player: String,
    /// The cracks drawn on a block being mined here, by id (in
    /// [`Content::crack_sets`]).
    pub cracks: Option<String>,
    /// How damaged blocks mend by themselves here; none if they don't.
    pub mending: Option<Mending>,
    /// Its sky and days.
    pub sky: Sky,
    pub calendar: Option<Calendar>,
    /// How it rains; none if it never does.
    pub weather: Option<Climate>,
    pub ground: Ground,
    pub strata: Option<Strata>,
    pub bed_patches: Option<super::schema::BedPatchesDef<BlockState>>,
    pub sea: Sea,
    /// Its `surface` placements, in the order it lists them.
    pub covers: Vec<Cover>,
    pub shape: Shape,
    pub trees: Option<Trees>,
    pub structures: Option<Structures>,
    /// Its `depth` placements, in the order it lists them.
    pub veins: Vec<Veins>,
    /// Its biomes; none, the planet's ground and shape everywhere.
    pub biomes: Option<Biomes>,
    /// Its `pools` placements, in the order it lists them.
    pub pools: Vec<Pools>,
    /// Its `rocks` placements, in the order it lists them.
    pub rocks: Vec<Rocks>,
    /// How its air, temperature and the like change survival players'
    /// stats, by where they are.
    pub atmosphere: Vec<super::hazard::Atmosphere>,
    /// The music played here, if any.
    pub music: Option<Music>,
    /// Its background sounds: each looped while its `when` holds.
    pub ambience: Vec<Track>,
}

/// Where a planet is for ships (`crate::ship`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Space {
    pub landing: IVec3,
    pub radius: i32,
    pub flight_seconds: f32,
    /// In steps from the system's middle.
    pub orbit: f32,
    /// Steps of fuel leaving it takes for each unit of its gravity.
    pub climb: f32,
}

/// A biome as it's defined (`biomes/`), its blocks worked out: a planet
/// that lists it fills in what it leaves out ([`PlanetBiome`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Biome {
    pub name: Option<String>,
    /// Its range in each of the climate noises it names, by name.
    pub climate: Vec<(String, f32, f32)>,
    pub top: Option<BlockState>,
    pub soil: Option<BlockState>,
    pub depth: Option<i32>,
    pub shore: Option<BlockState>,
    pub bed: Option<BlockState>,
    pub land: BiomeLand,
    /// What it places, beside what its planet does.
    pub features: Features,
}

/// How a biome changes the planet's `land`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiomeLand {
    /// Blocks added to the height.
    pub height: f32,
    /// What the hills' height is multiplied by.
    pub hills: f32,
    /// What the ruggedness is multiplied by.
    pub rugged: f32,
    /// How wide the rivers are.
    pub rivers: f32,
    /// How much of the land the plateaus take.
    pub plateaus: f32,
}

impl BiomeLand {
    /// The land as the planet says, unchanged.
    pub const PLANET: Self = Self {
        height: 0.0,
        hills: 1.0,
        rugged: 1.0,
        rivers: 1.0,
        plateaus: 1.0,
    };
}

/// A planet's biomes, and the climate that picks among them.
#[derive(Debug, Clone, PartialEq)]
pub struct Biomes {
    /// The planet's own climate noises, by name, in order: climate `i`
    /// in a biome's ranges is [`LAND_CLIMATE`]'s first, then these.
    pub climate: Vec<(String, Noise)>,
    /// Optional independent region fields, with bias in list order.
    pub regions: Option<Regions>,
    /// How much further off than the nearest another biome may be and
    /// still shape the land: more than 0, at most [`MAX_BLEND`].
    pub blend: f32,
    /// At least one, at most [`MAX_BIOMES`], in the order the planet
    /// lists them.
    pub list: Vec<PlanetBiome>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Regions {
    pub scale: f32,
    pub warp: f32,
    pub climate_weight: f32,
    pub elevation_scale: f32,
    pub transition: f32,
    pub bias: Vec<f32>,
}

/// One of a planet's biomes, all filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanetBiome {
    pub name: String,
    pub id: String,
    /// Where it is: (climate, low, high), with climate counted as in
    /// [`Biomes::climate`].
    pub ranges: Vec<(usize, f32, f32)>,
    /// Its ground: its own, and the planet's where it says none.
    pub ground: Ground,
    pub land: BiomeLand,
    /// What it places, beside what its planet does, each only in it.
    pub features: Features,
}

/// Where a planet's veins of one kind are: in square columns of cells
/// `cell` blocks across, `count` in each, `depth` under the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct Veins {
    /// Repeat below sea level in bands as tall as the depth range.
    pub repeat_below: bool,
    /// Check depth and biome at each block, not only at the start.
    pub contained: bool,
    pub vein: Vein,
    /// Under the top of the ground, from the first to the second: 0 is
    /// the top's own voxel.
    pub depth: (i32, i32),
    pub cell: i32,
    /// How many in each cell: the whole number, and one more in this
    /// many thousandths of them.
    pub count: (u32, u64),
    /// Only in this of the planet's biomes (where the vein starts), if
    /// it's a biome's.
    pub biome: Option<u8>,
}

/// Where a planet's pools of one kind are: in square columns of cells
/// `cell` blocks across, `count` in each, sunk into the top of the
/// ground or `depth` under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pools {
    /// The biome of the middle column, or anywhere for a planet placement.
    pub biome: Option<u8>,
    pub pool: Pool,
    /// How far under the top of the ground their middles are, from the
    /// first to the second; `None` for pools sunk into the top.
    pub depth: Option<(i32, i32)>,
    pub cell: i32,
    /// How many in each cell: the whole number, and one more in this
    /// many thousandths of them.
    pub count: (u32, u64),
    /// Clear this radius around the origin and player start.
    pub clearing: i32,
}

/// Where a planet's rock formations of one kind stand: in square
/// columns of cells `cell` blocks across, `count` in each.
#[derive(Debug, Clone, PartialEq)]
pub struct Rocks {
    /// The biome of the middle column, or anywhere for a planet placement.
    pub biome: Option<u8>,
    pub rock: Rock,
    pub cell: i32,
    /// How many in each cell: the whole number, and one more in this
    /// many thousandths of them.
    pub count: (u32, u64),
    /// Clear this radius around the origin and player start.
    pub clearing: i32,
}

/// Where a planet's structures stand: in square cells `cell` blocks
/// across, at most one a cell, with a chance, picked by weight (all 1
/// for now).
#[derive(Debug, Clone, PartialEq)]
pub struct Structures {
    /// The biome of the middle column, or anywhere for a planet placement.
    pub biome: Option<u8>,
    pub cell: i32,
    /// In thousandths.
    pub per_thousand: u64,
    /// At least one, each with a weight of at least 1.
    pub place: Vec<(StructureFeature, u64)>,
}

/// What a planet's ground is made of, from the top down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ground {
    pub top: BlockState,
    pub soil: BlockState,
    /// Blocks of soil under the top.
    pub depth: i32,
    pub rock: BlockState,
    pub shore: BlockState,
    pub bed: BlockState,
}

/// A planet's seas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sea {
    /// A fluid's block.
    pub fluid: BlockState,
    /// Air below this height is the fluid.
    pub level: i32,
    /// How many columns of sea the world is taken to have (at least 1):
    /// what the sea gives or takes in moves its level by that much spread
    /// over them.
    pub area: u64,
    /// How much of the fluid each voxel at its surface has, just under
    /// `level`, in [`FULL_FLUID`] units: 1 to all of it.
    pub fill: u16,
}

impl Sea {
    /// The height of its surface, in [`FULL_FLUID`] units from y = 0.
    pub fn surface(&self) -> i64 {
        (self.level as i64 - 1) * FULL_FLUID as i64 + self.fill as i64
    }
}

/// What grows or lies here and there on the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct Cover {
    /// First world generator that places this cover.
    pub since_generator: u32,
    /// The states of one block, at least one: each is in any of them, at
    /// random. With `kinds`, those of each of them in turn.
    pub blocks: Vec<BlockState>,
    /// What it chooses among by which trees grow there, the first whose
    /// range holds the pick of the [`Trees`] beside it; nothing where none
    /// does. Empty for one that's the same everywhere.
    pub kinds: Vec<CoverKind>,
    /// The ground blocks it stands on, by its `support`: of its biomes'
    /// tops, shores and rock (a biome's own cover, only that biome's), or
    /// the planet's where it has none.
    pub on: Vec<BlockState>,
    /// Whether it goes only on the ground's top, never its shore or rock:
    /// a block with no `support`, which would stand on anything.
    pub top_only: bool,
    /// How many columns in a thousand it grows on.
    pub per_thousand: u64,
    /// Only in this of the planet's biomes, if it's a biome's.
    pub biome: Option<u8>,
}

/// One of what a [`Cover`] chooses among, where the trees' pick is from
/// `from` (included) to `to`.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverKind {
    /// Which of the cover's `blocks` are its states.
    pub blocks: Range<usize>,
    pub from: f32,
    pub to: f32,
}

/// A noise's size and layers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    /// Of its largest features, in blocks sideways. More than 0.
    pub scale: f32,
    /// 1 to [`MAX_OCTAVES`].
    pub octaves: u32,
}

/// A point a spline passes through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knot {
    pub x: f32,
    pub y: f32,
    /// The curve's slope there.
    pub slope: f32,
}

/// A circle and the edge it eases out over, in blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub radius: f32,
    pub edge: f32,
}

/// The shape of a planet's land, by the generator that makes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Land(Box<Land>),
    Masses(Masses),
}

impl Shape {
    /// The height trees' kinds are picked from: the land's where all its
    /// noise is 0.
    pub fn height(&self) -> f32 {
        match self {
            Self::Land(land) => land.height,
            Self::Masses(masses) => masses.height,
        }
    }

    /// The land's shape, if it's `land`.
    pub fn land(&self) -> Option<&Land> {
        match self {
            Self::Land(land) => Some(land),
            Self::Masses(_) => None,
        }
    }

    /// The land's shape to change, if it's `land`.
    pub fn land_mut(&mut self) -> Option<&mut Land> {
        match self {
            Self::Land(land) => Some(land),
            Self::Masses(_) => None,
        }
    }
}

/// A 3D noise's size and layers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise3 {
    /// Of its largest features, in blocks sideways. More than 0.
    pub scale: f32,
    /// How much smaller its features are upwards than sideways. More
    /// than 0.
    pub squash: f32,
    /// 1 to [`MAX_OCTAVES`].
    pub octaves: u32,
}

/// Overhangs on `land`: 3D noise moving the ground in or out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overhangs {
    pub noise: Noise3,
    /// The most, in blocks, where the land is at its most rugged: 0 to
    /// [`MAX_OVERHANG`].
    pub depth: f32,
}

/// Cliffs on `land`: steps of ledge and cliff where it's rugged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cliffs {
    /// Each step's height, in blocks: 1 to [`MAX_STEP`].
    pub step: f32,
    /// The share of a step that's ledge: 0 to under 1.
    pub ledge: f32,
    /// The noise moving the steps up and down: its size sideways.
    pub scale: f32,
}

/// The `masses` generator's shape: solid where 3D noise plus a curve by
/// height is above 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Masses {
    /// The height trees' kinds are picked from.
    pub height: f32,
    pub noise: Noise3,
    /// Height to what's added to the noise. Above 1 below its first knot
    /// and under -1 above its last, at most [`MAX_MASSES_SPAN`] apart.
    pub density: Vec<Knot>,
}

/// The shape of `land`. Each curve is at least one knot, in order of
/// `x`.
#[derive(Debug, Clone, PartialEq)]
pub struct Land {
    /// Local height constraints (centre, elevation, level radius and fade).
    pub shelves: Vec<(Vec2, f32, Ring)>,
    /// The ground's height where all the noise is 0.
    pub height: f32,
    pub hills: Noise,
    /// How far the hills move the ground up or down.
    pub hill_height: f32,
    pub continents: Noise,
    /// Continentalness to height, from `height`.
    pub continental_height: Vec<Knot>,
    /// Continentalness to how big mountains get, 0 to 1.
    pub mountains: Vec<Knot>,
    pub erosion: Noise,
    /// Erosion to ruggedness, 0 to 1.
    pub ruggedness: Vec<Knot>,
    pub peaks: Noise,
    /// Ridges (0 in valleys, 1 on crests) to height, at full ruggedness.
    pub peak_height: Vec<Knot>,
    /// Ground this far above `height` and higher is bare rock.
    pub rock_line: i32,
    /// Ground this steep, in blocks up a block across, is bare rock.
    pub cliff: f32,
    /// Around the origin, the hills alone.
    pub calm: Option<Ring>,
    pub overhangs: Option<Overhangs>,
    pub cliffs: Option<Cliffs>,
    pub caves: Option<Caves>,
    pub rivers: Option<Rivers>,
    pub plateaus: Option<Plateaus>,
}

/// Rivers on `land`: see the schema's `RiversDef`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rivers {
    pub noise: Noise,
    /// More than 0, at most 1.
    pub width: f32,
    /// More than 0, at most 1.
    pub banks: f32,
    pub bed: f32,
    /// More than 0.
    pub reach: f32,
}

/// Plateaus on `land`: see the schema's `PlateausDef`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plateaus {
    pub noise: Noise,
    pub threshold: f32,
    /// More than 0.
    pub edge: f32,
    /// Over the shape's `height`: more than 0.
    pub height: f32,
}

/// Growth on the inside of a dry cave.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaveCover {
    pub floor: Option<BlockState>,
    pub ceiling: Option<BlockState>,
    pub below: i32,
    pub scale: f32,
    pub threshold: f32,
    pub per_thousand: u64,
}

/// Caves under `land`'s surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caves {
    /// How far under the surface they reach: 1 to [`MAX_CAVE_DEPTH`].
    pub depth: i32,
    /// Two noises of this, and how near 0 both are in a tunnel (0 to 1).
    pub tunnels: Option<(Noise3, f32)>,
    pub caverns: Option<Caverns>,
}

/// Caves' caverns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caverns {
    pub noise: Noise3,
    /// -1 to 1.
    pub threshold: f32,
    /// Blocks under the surface they start: 0 to the caves' depth.
    pub below: i32,
}

/// Where a planet's trees grow, and which.
#[derive(Debug, Clone, PartialEq)]
pub struct Trees {
    /// The cells' size, in blocks: 2 to [`MAX_CELL`].
    pub cell: i32,
    pub forests: Noise,
    /// The forest noise to the chance a cell grows a tree.
    pub chance: Vec<Knot>,
    /// Around where players start, none.
    pub clearing: Option<Ring>,
    pub kinds: Noise,
    /// Blocks of height that add 1 to the pick.
    pub altitude: f32,
    /// One tree in this many is any of `grow`; 0, none.
    pub strays: u64,
    /// At least one.
    pub grow: Vec<Grow>,
    /// Only in this of the planet's biomes, if it's a biome's.
    pub biome: Option<u8>,
}

impl Trees {
    /// The most blocks any of its trees reach sideways from their trunks.
    pub fn reach(&self) -> i32 {
        self.grow
            .iter()
            .map(|grow| grow.tree.reach())
            .max()
            .unwrap_or(0)
    }
}

/// A tree that grows where the pick is from `from` (included) to `to`.
#[derive(Debug, Clone, PartialEq)]
pub struct Grow {
    pub tree: Tree,
    pub from: f32,
    pub to: f32,
}

impl Content {
    /// The planet the world is on: the one its `world.json5` names
    /// ([`Self::set_planet`]), or before a world says, the first loaded.
    /// None if no mod has one, and then the world is air.
    pub fn planet(&self) -> Option<&Planet> {
        self.planets.get(self.world_planet)
    }

    /// Puts the world on planet `id`. An error, changing nothing, if
    /// there's no such planet.
    pub fn set_planet(&mut self, id: &str) -> Result<(), String> {
        let index = self
            .planets
            .iter()
            .position(|planet| planet.id == id)
            .ok_or_else(|| format!("there's no planet `{id}`"))?;
        self.world_planet = index;
        self.cracks = self.planets_cracks();
        Ok(())
    }

    /// What a new player starts with on the world's planet, if anything.
    pub fn kit(&self) -> Option<&super::Kit> {
        self.kits.get(self.planet()?.kit.as_ref()?)
    }

    /// The rules a player plays by, on the world's planet: how much health
    /// they have, how far they reach, how much they carry and the like.
    /// Both sides read every one of them from here, so what else changes
    /// them (gear, say) has one place to go. With no planet the world is
    /// air, and a player there can do nothing.
    pub fn player_rules(&self) -> &PlayerRules {
        (self.planet())
            .and_then(|planet| self.players.get(&planet.player))
            .unwrap_or(&super::player::NO_PLANET)
    }

    /// What gravity is multiplied by on the world's planet: 1 with none.
    /// Both sides move players by it.
    pub fn gravity(&self) -> f64 {
        self.planet()
            .map_or(1.0, |planet| f64::from(planet.gravity))
    }

    /// How damaged blocks mend on the world's planet, if they do.
    pub fn mending(&self) -> Option<Mending> {
        self.planet()?.mending
    }

    /// The crack images the world's planet names, as asset paths: none
    /// if it names none. What [`Self::cracks`] is kept as.
    pub(super) fn planets_cracks(&self) -> Vec<String> {
        self.planet()
            .and_then(|planet| self.crack_sets.get(planet.cracks.as_ref()?))
            .cloned()
            .unwrap_or_default()
    }
}

/// The longest damaged blocks may take to start mending, or to mend: a
/// day, in seconds.
pub const MAX_MENDING: f32 = 86_400.0;

/// How a planet's damaged blocks mend, checked.
fn bake_mending(def: &MendingDef) -> Result<Mending, String> {
    // Less, and a hit landing a little late could find some of the last
    // one's damage gone.
    if !(1.0..=MAX_MENDING).contains(&def.delay) {
        return Err(format!(
            "`delay` must be from 1 to {MAX_MENDING}, not {}",
            def.delay
        ));
    }
    if !(def.time > 0.0 && def.time <= MAX_MENDING) {
        return Err(format!(
            "`time` must be more than 0, and at most {MAX_MENDING}, not {}",
            def.time
        ));
    }
    Ok(Mending {
        delay: ticks(def.delay),
        time: ticks(def.time),
    })
}

/// The furthest out a planet's `orbit` may be, and the most its `climb`.
const MAX_STEPS: f32 = 10_000.0;

impl Space {
    /// Leave room for the search, hull and neighbours even at the world boundary.
    pub fn valid_aim(aim: IVec3) -> bool {
        aim.as_dvec3().abs().max_element() <= crate::player::WORLD_LIMIT - 64.0
    }
}

fn bake_space(def: SpaceDef) -> Result<Space, String> {
    for (field, value) in [("orbit", def.orbit), ("climb", def.climb)] {
        if !(0.0..=MAX_STEPS).contains(&value) {
            return Err(format!(
                "`space.{field}` must be from 0 to {MAX_STEPS}, not {value}"
            ));
        }
    }
    if !(1..=24).contains(&def.radius) {
        return Err("`space.radius` must be from 1 to 24".into());
    }
    if !(2.0..=60.0).contains(&def.flight_seconds) {
        return Err("`space.flight_seconds` must be from 2 to 60".into());
    }
    let landing = IVec3::from_array(def.landing);
    if !Space::valid_aim(landing) {
        return Err("`space.landing` is outside the playable world".into());
    }
    Ok(Space {
        landing,
        radius: def.radius as i32,
        flight_seconds: def.flight_seconds,
        orbit: def.orbit,
        climb: def.climb,
    })
}

/// Tables indexed by the original block state. Ore, facing and other
/// properties survive a change of the host material.
#[derive(Debug, Clone, PartialEq)]
pub struct Strata {
    pub noise: Noise3,
    pub materials: Vec<(super::schema::RockRegionDef, Vec<BlockState>)>,
    pub region_scale: f32,
    pub deposit_weight: f32,
    pub deep_deposit_weight: f32,
    pub intrusion_weight: f32,
    pub depth: f32,
}

fn bake_strata(
    def: &super::schema::StrataDef,
    rock: BlockState,
    namespace: &str,
    content: &Content,
) -> Result<Strata, String> {
    let noise = noise3("strata", def.scale, def.squash, def.octaves)?;
    if !(1..=32).contains(&def.materials.len()) {
        return Err("strata needs 1 to 32 materials".into());
    }
    let ground = content.block_of(rock);
    let mut blocks = vec![ground];
    for id in &def.blocks {
        let id = qualify(id, namespace)?;
        blocks.push(
            content
                .block(&id)
                .ok_or_else(|| format!("strata: unknown block {id}"))?,
        );
    }
    for b in &blocks {
        if !b
            .properties
            .iter()
            .any(|p| p.name == def.property && p.materials)
        {
            return Err(format!(
                "strata: {} needs material property {}",
                b.id, def.property
            ));
        }
    }
    let mut materials = Vec::new();
    if !(1.0..=MAX_HEIGHT).contains(&def.region_scale) || !(1.0..=MAX_HEIGHT).contains(&def.depth) {
        return Err(format!(
            "strata region_scale and depth must be 1 to {MAX_HEIGHT}"
        ));
    }
    let deep_deposit_weight = def.deep_deposit_weight.unwrap_or(def.deposit_weight);
    if [
        def.deposit_weight,
        deep_deposit_weight,
        def.intrusion_weight,
    ]
    .iter()
    .any(|v| !(0.0..=16.0).contains(v))
    {
        return Err("strata deposit and intrusion weights must be 0 to 16".into());
    }
    for r in &def.materials {
        let material = qualify(&r.material, namespace)?;
        if [r.bias, r.inland, r.erosion, r.rugged, r.river, r.deep]
            .iter()
            .any(|v| !(-16.0..=16.0).contains(v))
        {
            return Err(format!("strata: {material} weights must be -16 to 16"));
        }
        if materials
            .iter()
            .any(|(prior, _): &(super::schema::RockRegionDef, _)| prior.material == material)
        {
            return Err(format!("strata: duplicate material {material}"));
        }
        let mut table: Vec<_> = (0..content.states.len())
            .map(|i| BlockState(i as u16))
            .collect();
        for b in &blocks {
            for state in b.states() {
                let mut values = super::str_pairs(&content.state(state).values);
                for (key, value) in &mut values {
                    if *key == def.property {
                        *value = &material;
                    }
                }
                table[state.0 as usize] = b.state(&values).ok_or_else(|| {
                    format!(
                        "strata: {} cannot use {material} for {}",
                        b.id, def.property
                    )
                })?;
            }
        }
        materials.push((
            super::schema::RockRegionDef {
                material,
                ..r.clone()
            },
            table,
        ));
    }
    Ok(Strata {
        noise,
        materials,
        region_scale: def.region_scale,
        depth: def.depth,
        deposit_weight: def.deposit_weight,
        deep_deposit_weight,
        intrusion_weight: def.intrusion_weight,
    })
}

/// Resolve all states once. Reject bad dimensions before using them for
/// spatial indexing, and porous floors before entrusting pools to them.
fn bake_galleries(
    def: &super::schema::GalleriesDef,
    content: &Content,
    namespace: &str,
    ground: Ground,
) -> Result<Galleries, String> {
    use super::schema::{GalleriesDef, HabitatDef};
    fn check(field: &str, n: f32, min: f32, max: f32) -> Result<(), String> {
        if !(min..=max).contains(&n) {
            return Err(format!("`{field}` of {n}: it's {min} to {max}"));
        }
        Ok(())
    }
    let spacing = def.spacing as f32;
    check("galleries.spacing", spacing, 72., 160.)?;
    // Worst case after junction jitter and the level landings on
    // each curve. Keep even the shortest route to one block per step.
    let shortest = spacing - 2. * Galleries::HORIZONTAL_JITTER as f32;
    let jitter = Galleries::VERTICAL_JITTER as f32;
    let max_drop = (spacing / 2.)
        .min(shortest * Galleries::PATH_GRADE - 2. * jitter)
        .floor();
    let rise = (spacing * Galleries::EXIT_GRADE - jitter).floor();
    check(
        "galleries.exit_height",
        def.exit_height as f32,
        1.,
        rise - 20.,
    )?;
    let max_start = (rise - def.exit_height as f32).min(64.);
    check("galleries.drop", def.drop as f32, 28., max_drop)?;
    check("galleries.start", def.start as f32, 20., max_start)?;
    check("galleries.entrances", def.entrances, 0., 1.)?;
    check("galleries.descent", def.descent, 0., 1.)?;
    check("galleries.clearing", def.clearing as f32, 0., MAX_HEIGHT)?;
    check("galleries.depth", def.depth, 1., MAX_HEIGHT)?;
    check("galleries.rift_chance", def.rift_chance, 0., 1.)?;
    let [shallow, deep] = def.rift_depths;
    if shallow > deep || deep > 48 || (def.rift_chance > 0. && shallow == 0) {
        return Err(
            "galleries.rift_depths must be ordered, at most 48 and positive for rifts".into(),
        );
    }
    check(
        "galleries.landmark_spacing",
        def.landmark_spacing as f32,
        0.,
        256.,
    )?;
    check("galleries.arch_chance", def.arch_chance, 0., 1.)?;
    check("galleries.branch_chance", def.branch_chance, 0., 1.)?;
    if let Some([start, end]) = def.relief_depths {
        check("galleries.relief_depths start", start, 0., MAX_HEIGHT)?;
        check("galleries.relief_depths end", end, start + 1., MAX_HEIGHT)?;
    } else if def.branch_chance > 0. {
        return Err("galleries.branch_chance needs relief_depths".into());
    }
    if def.habitats.iter().map(|h| h.landmark_chance).sum::<f32>() > 1. {
        return Err("galleries landmark chances must sum to at most 1".into());
    }
    if !def
        .habitats
        .iter()
        .any(|h| h.min_depth == 0 && h.landmark_chance == 0.)
    {
        return Err("`galleries.habitats` needs at least one habitat at depth zero".into());
    }
    noise3("galleries", def.scale, def.squash, 2)?;
    let mut habitats = Vec::new();
    for (i, h) in def.habitats.iter().enumerate() {
        let at = format!("galleries.habitats[{i}]");
        for (field, value, min, max) in [
            ("landmark_chance", h.landmark_chance, 0., 1.),
            ("bias", h.bias, -1., 1.),
            ("deep", h.deep, -1., 1.),
            ("width", h.width, 3., 7.),
            ("radius", h.radius, 9., 20.),
            ("height", h.height, 5., 16.),
            ("chance", h.chance, 0., 1.),
            ("pool_chance", h.pool_chance, 0., 1.),
            ("pool_radius", h.pool_radius, 2., 12.),
            ("channel_chance", h.channel_chance, 0., 1.),
            ("min_depth", h.min_depth as f32, 0., MAX_HEIGHT),
            ("fringe_chance", h.fringe_chance, 0., 1.),
            ("richness[0]", h.richness[0], 0., 1.),
            ("richness[1]", h.richness[1], 0., 1.),
            ("below", h.below as f32, 0., MAX_HEIGHT),
        ] {
            check(&format!("{at}.{field}"), value, min, max)?;
        }
        let resolve = |s: &StateDef| {
            block_state(&s.block, &s.properties, namespace, content)
                .map_err(|e| format!("{at}: {e}"))
        };
        if let Some(end) = h.max_depth
            && (h.landmark_chance == 0. || end < h.min_depth || end as f32 > MAX_HEIGHT)
        {
            return Err(format!(
                "{at}.max_depth needs a landmark and a valid depth range"
            ));
        }
        let roots = h.roots.as_ref().map(resolve).transpose()?;
        if let Some(root) = roots
            && (content.state(root).collision.is_empty()
                || content.state(root).is_fluid()
                || content.block_of(root).has_block_entity()
                || content.block_of(root).support.is_some())
        {
            return Err(format!("{at}.roots needs a solid standalone block"));
        }
        let floor = resolve(&h.floor)?;
        let fluid = h.fluid.as_ref().map(resolve).transpose()?;
        let deposit = h.deposit.as_ref().map(resolve).transpose()?;
        if fluid.is_some_and(|s| content.state(s).fluid.is_none()) {
            return Err(format!("{at}.fluid must be a fluid"));
        }
        for s in [ground.rock, floor].into_iter().chain(deposit) {
            if content.state(s).fluid_room != 0 || content.state(s).collision.is_empty() {
                return Err(format!(
                    "{at}: rock, floor and deposit must hold fluid and be solid"
                ));
            }
        }
        let plant = |s: &StateDef| {
            let block = resolve(s)?;
            if block.is_air()
                || content.state(block).fluid.is_some()
                || !content.state(block).collision.is_empty()
            {
                return Err(format!(
                    "{at}: growth must be a passable block, neither air nor fluid"
                ));
            }
            Ok(block)
        };
        let fringe = h.fringe.as_ref().map(plant).transpose()?;
        let standing = h.plant.as_ref().map(plant).transpose()?;
        let hanging = h.hanging.as_ref().map(plant).transpose()?;
        // Paths can cross soil, exposed veins and different host strata.
        // Only fringe, which is always on the configured floor, can
        // depend on a particular substrate.
        for block in [standing, hanging].into_iter().flatten() {
            if content
                .block_of(block)
                .support
                .as_ref()
                .is_some_and(|s| !matches!(s.by, super::SupportBy::Solid))
            {
                return Err(format!(
                    "{at}: plant and hanging must allow any solid support"
                ));
            }
        }
        use super::Direction::{Down, Up};
        for (growth, side, on) in [
            (fringe, Down, floor),
            (standing, Down, floor),
            (standing, Down, ground.rock),
            (standing, Down, deposit.unwrap_or(floor)),
            (hanging, Up, ground.rock),
        ] {
            if let Some(block) = growth
                && (content.support_side(block).is_some_and(|s| s != side)
                    || !content.supports(block, on))
            {
                return Err(format!("{at}: unsupported growth on {side:?} side"));
            }
        }
        habitats.push(HabitatDef {
            landmark_chance: h.landmark_chance,
            max_depth: h.max_depth,
            roots,
            width: h.width,
            height: h.height,
            radius: h.radius,
            bias: h.bias,
            deep: h.deep,
            floor,
            local_floor: h.local_floor,
            fluid,
            deposit,
            fringe,
            fringe_chance: h.fringe_chance,
            plant: standing,
            hanging,
            chance: h.chance,
            pool_chance: h.pool_chance,
            pool_radius: h.pool_radius,
            min_depth: h.min_depth,
            channel_chance: h.channel_chance,
            richness: h.richness,
            below: h.below,
        });
    }
    Ok(GalleriesDef {
        spacing: def.spacing,
        drop: def.drop,
        start: def.start,
        exit_height: def.exit_height,
        entrances: def.entrances,
        descent: def.descent,
        clearing: def.clearing,
        scale: def.scale,
        squash: def.squash,
        depth: def.depth,
        rift_chance: def.rift_chance,
        rift_depths: def.rift_depths,
        arch_chance: def.arch_chance,
        landmark_spacing: def.landmark_spacing,
        relief_depths: def.relief_depths,
        branch_chance: def.branch_chance,
        habitats,
    })
}

/// Bakes planet `id`, from mod `namespace`.
pub fn bake_planet(
    id: &str,
    def: &PlanetDef,
    namespace: &str,
    content: &Content,
) -> Result<Planet, String> {
    let state = |field: &str, def: &StateDef| {
        block_state(&def.block, &def.properties, namespace, content)
            .map_err(|error| format!("`{field}`: {error}"))
    };
    let mut sites: Vec<(IVec3, Arc<Structure>)> = Vec::new();
    for site in &def.sites {
        let id = qualify(&site.structure, namespace)?;
        let structure = content
            .structure(&id)
            .ok_or_else(|| format!("unknown site structure `{id}`"))?;
        for axis in site.at {
            level("sites.at", axis)?;
        }
        let min = IVec3::from_array(site.at);
        for &(other, ref existing) in &sites {
            if min.xz().cmplt((other + existing.size).xz()).all()
                && other.xz().cmplt((min + structure.size).xz()).all()
            {
                return Err(format!("site `{id}` overlaps `{}`", existing.id));
            }
        }
        sites.push((min, Arc::new(structure.clone())));
    }
    let mut sky = bake_sky(&def.sky)?;
    for (i, other) in sky.bodies.planets.iter_mut().enumerate() {
        other.planet = qualify(&other.planet, namespace)
            .map_err(|error| format!("`sky.planets` {}: `planet`: {error}", i + 1))?;
        if other.planet == id {
            return Err(format!(
                "`sky.planets` {}: `planet`: a planet isn't in its own sky",
                i + 1
            ));
        }
    }
    if def.ground.depth > MAX_DEPTH {
        return Err(format!(
            "`ground.depth` of {}: it's 0 to {MAX_DEPTH}",
            def.ground.depth
        ));
    }
    let shore = state("ground.shore", &def.ground.shore)?;
    let bed_patches = if let Some(patch) = &def.ground.bed_patches {
        if !(1.0..=MAX_HEIGHT).contains(&patch.scale) || !(-1.0..=1.0).contains(&patch.threshold) {
            return Err(format!(
                "ground.bed_patches needs scale 1 to {MAX_HEIGHT} and threshold -1 to 1"
            ));
        }
        Some(super::schema::BedPatchesDef {
            sediment: state("ground.bed_patches.sediment", &patch.sediment)?,
            scale: patch.scale,
            threshold: patch.threshold,
        })
    } else {
        None
    };
    let ground = Ground {
        top: state("ground.top", &def.ground.top)?,
        soil: state("ground.soil", &def.ground.soil)?,
        depth: def.ground.depth as i32,
        rock: state("ground.rock", &def.ground.rock)?,
        shore,
        bed: shore,
    };
    let fluid = state("sea.fluid", &def.sea.fluid)?;
    if content.state(fluid).fluid.is_none() {
        return Err(format!(
            "`sea.fluid`: block `{}` isn't a fluid",
            content.block_of(fluid).id
        ));
    }
    let strata = def
        .strata
        .as_ref()
        .map(|d| bake_strata(d, ground.rock, namespace, content))
        .transpose()?;
    let shape = bake_shape(&def.shape)?;
    if def.galleries.is_some() && (shape.land().is_none() || def.cave_cover.is_some()) {
        return Err("galleries needs land without cave_cover".into());
    }
    let galleries = def
        .galleries
        .as_ref()
        .map(|g| bake_galleries(g, content, namespace, ground))
        .transpose()?;
    let cave_cover = if let Some(c) = &def.cave_cover {
        let caves = shape
            .land()
            .and_then(|land| land.caves)
            .ok_or("cave_cover needs land with caves")?;
        if c.floor.is_none() && c.ceiling.is_none() {
            return Err("cave_cover needs a floor or ceiling block".into());
        }
        if c.below > caves.depth as u32
            || !(1.0..=MAX_HEIGHT).contains(&c.scale)
            || !(-1.0..=1.0).contains(&c.threshold)
            || !(0.0..=1.0).contains(&c.chance)
        {
            return Err("cave_cover: check depth, scale, threshold and chance".into());
        }
        let growth = |def: &StateDef| {
            let block = state("cave_cover", def)?;
            if block.is_air() || content.state(block).fluid.is_some() {
                return Err("cave_cover can't place air or a fluid".to_string());
            }
            Ok(block)
        };
        Some(CaveCover {
            floor: c.floor.as_ref().map(growth).transpose()?,
            ceiling: c.ceiling.as_ref().map(growth).transpose()?,
            below: c.below as i32,
            scale: c.scale,
            threshold: c.threshold,
            per_thousand: (c.chance * 1000.).round() as u64,
        })
    } else {
        None
    };
    let (
        Features {
            covers,
            trees,
            structures,
            veins,
            pools,
            rocks,
        },
        biomes,
    ) = bake_regions(
        &def.features,
        def.biomes.as_ref(),
        ground,
        strata.as_ref(),
        namespace,
        content,
    )?;
    let kit = def
        .kit
        .as_ref()
        .map(|kit| qualify(kit, namespace))
        .transpose()
        .map_err(|error| format!("`kit`: {error}"))?;
    let player = qualify(&def.player, namespace).map_err(|error| format!("`player`: {error}"))?;
    let cracks = def
        .cracks
        .as_ref()
        .map(|cracks| qualify(cracks, namespace))
        .transpose()
        .map_err(|error| format!("`cracks`: {error}"))?;
    let grave = (def.grave.as_ref())
        .map(|grave| grave_block(grave, namespace, content))
        .transpose()
        .map_err(|error| format!("`grave`: {error}"))?;
    let gravity = def.gravity.unwrap_or(1.0);
    let (weakest, strongest) = GRAVITY;
    if !(weakest..=strongest).contains(&gravity) {
        return Err(format!(
            "`gravity` must be from {weakest} to {strongest}, not {gravity}"
        ));
    }
    let mending = (def.mending.as_ref())
        .map(bake_mending)
        .transpose()
        .map_err(|error| format!("`mending`: {error}"))?;
    let space = def.space.map(bake_space).transpose()?;
    let atmosphere = super::hazard::bake_atmosphere(&def.atmosphere, namespace, content)?;
    let music = (def.music.as_ref())
        .map(|music| bake_music(music, namespace, content))
        .transpose()?;
    let weather = def
        .weather
        .as_ref()
        .map(|weather| {
            let fluid = state("weather.fluid", &weather.fluid)?;
            let Some(rained) = &content.state(fluid).fluid else {
                return Err(format!(
                    "`weather.fluid`: block `{}` isn't a fluid",
                    content.block_of(fluid).id
                ));
            };
            let sound = (weather.sound.as_ref())
                .map(|sound| super::sound::sound_ref("weather.sound", sound, namespace, content))
                .transpose()?;
            bake_climate(
                weather,
                fluid,
                rained.view_color,
                rained.film,
                sound,
                |sound| {
                    super::sound::sound_ref("weather.variants.sound", sound, namespace, content)
                },
            )
        })
        .transpose()?;
    let calendar = def
        .calendar
        .as_ref()
        .map(|c| bake_calendar(c, &sky, weather.as_ref()))
        .transpose()?;
    let ambience = (def.ambience.iter().enumerate())
        .map(|(i, ambience)| {
            let field = format!("ambience[{i}]");
            let sound = super::sound::sound_ref(
                &format!("{field}.sound"),
                &ambience.sound,
                namespace,
                content,
            )?;
            super::hazard::check_when(&format!("{field}.when"), &ambience.when)?;
            Ok(Track {
                sound,
                biomes: Vec::new(),
                when: ambience.when,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Planet {
        cave_cover,
        galleries,
        sites,
        respawn_refuge: def.respawn_refuge,
        atmosphere,
        music,
        ambience,
        id: id.into(),
        name: def.name.clone().unwrap_or_else(|| title_case(id)),
        space,
        kit,
        grave,
        player,
        gravity,
        cracks,
        mending,
        sky,
        calendar,
        weather,
        ground,
        bed_patches,
        strata,
        sea: Sea {
            fluid,
            level: level("sea.level", def.sea.level)?,
            area: match def.sea.area {
                0 => return Err("`sea.area` of 0: it's at least 1".into()),
                area => area,
            },
            fill: bake_fill(def.sea.fill).map_err(|error| format!("`sea`: {error}"))?,
        },
        covers,
        shape,
        trees,
        structures,
        veins,
        biomes,
        pools,
        rocks,
    })
}

fn bake_regions(
    placements: &[PlacedFeatureDef],
    biomes: Option<&PlanetBiomesDef>,
    ground: Ground,
    strata: Option<&Strata>,
    namespace: &str,
    content: &Content,
) -> Result<(Features, Option<Biomes>), String> {
    let mut features = bake_features(placements, namespace, content)?;
    let mut biomes = biomes
        .map(|biomes| planet_biomes(biomes, ground, namespace, content))
        .transpose()
        .map_err(|error| format!("`biomes`: {error}"))?;
    // What the land's made of: with biomes, only theirs.
    let grounds: Vec<Ground> = (biomes.as_ref()).map_or(vec![ground], |biomes| {
        biomes.list.iter().map(|biome| biome.ground).collect()
    });
    let own = biomes.iter_mut().flat_map(|biomes| &mut biomes.list);
    for cover in
        (features.covers.iter_mut()).chain(own.flat_map(|biome| &mut biome.features.covers))
    {
        let grounds = match cover.biome {
            Some(biome) => &grounds[biome as usize..][..1],
            None => &grounds,
        };
        cover.top_only =
            (cover.blocks.iter()).any(|&block| content.block_of(block).support.is_none());
        cover.on = stood_on(cover, grounds, strata, content);
        if cover.on.is_empty() {
            let from = match cover.biome {
                Some(biome) => format!("`biomes`: `list` {}: its `features`", biome + 1),
                None => "`features`".to_owned(),
            };
            return Err(format!(
                "{from}: `{}` can't stand on any of the ground, by its `support`",
                content.block_of(cover.blocks[0]).id
            ));
        }
    }
    Ok((features, biomes))
}

/// A `rocks` placement of a `rock` feature.
fn bake_rocks(
    feature: &FeatureChoiceDef,
    def: &RocksPlacementDef,
    namespace: &str,
    content: &Content,
) -> Result<Rocks, String> {
    let FeatureChoiceDef::One(feature) = feature else {
        return Err("a `rocks` placement places one feature".into());
    };
    let id = qualify(feature, namespace)?;
    let rock = match content.feature(&id) {
        Some(Feature::Rock(rock)) => rock.clone(),
        Some(_) => {
            return Err(format!(
                "`{id}` isn't a `rock` feature, which a `rocks` placement places"
            ));
        }
        None => return Err(format!("no feature `{id}`")),
    };
    let cell = def.cell.min(POOL_CELL.1 as u32 + 1) as i32;
    if !(POOL_CELL.0..=POOL_CELL.1).contains(&cell) {
        return Err(format!(
            "`placement.cell` of {}: it's {} to {}",
            def.cell, POOL_CELL.0, POOL_CELL.1
        ));
    }
    if !(0.0..=MAX_POOLS_PER_CELL).contains(&def.count) {
        return Err(format!(
            "`placement.count` of {}: it's 0 to {MAX_POOLS_PER_CELL}",
            def.count
        ));
    }
    if def.clearing > MAX_VEIN_DEPTH as u32 {
        return Err(format!(
            "`placement.clearing` of {}: it's 0 to {MAX_VEIN_DEPTH}",
            def.clearing
        ));
    }
    let whole = def.count.floor();
    Ok(Rocks {
        biome: None,
        rock,
        cell,
        count: (whole as u32, ((def.count - whole) * 1000.0).round() as u64),
        clearing: def.clearing as i32,
    })
}

/// Bakes a biome, from mod `namespace`.
pub fn bake_biome(def: &BiomeDef, namespace: &str, content: &Content) -> Result<Biome, String> {
    let state = |field: &str, def: &Option<StateDef>| {
        def.as_ref()
            .map(|def| block_state(&def.block, &def.properties, namespace, content))
            .transpose()
            .map_err(|error| format!("`{field}`: {error}"))
    };
    let climate = (def.climate.iter())
        .map(|(name, &[low, high])| {
            let limit = if name == "elevation" { MAX_HEIGHT } else { 1.0 };
            let min = if name == "rugged" { 0.0 } else { -limit };
            if !(min..=limit).contains(&low) || !(min..=limit).contains(&high) || low > high {
                return Err(format!(
                    "`climate.{name}` of [{low}, {high}]: two numbers from {min} to {limit}, the first \
                     no more than the second"
                ));
            }
            Ok((name.clone(), low, high))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if let Some(depth) = def.ground.depth
        && depth > MAX_DEPTH
    {
        return Err(format!("`ground.depth` of {depth}: it's 0 to {MAX_DEPTH}"));
    }
    let land = &def.land;
    let multiplier = |field: &str, value: f32| {
        if !(0.0..=MAX_FACTOR).contains(&value) {
            return Err(format!("`{field}` of {value}: it's 0 to {MAX_FACTOR}"));
        }
        Ok(value)
    };
    let features = bake_features(&def.features, namespace, content)?;
    Ok(Biome {
        name: def.name.clone(),
        features,
        climate,
        top: state("ground.top", &def.ground.top)?,
        soil: state("ground.soil", &def.ground.soil)?,
        depth: def.ground.depth.map(|depth| depth as i32),
        shore: state("ground.shore", &def.ground.shore)?,
        bed: state("ground.bed", &def.ground.bed)?,
        land: BiomeLand {
            height: height("land.height", land.height)?,
            hills: multiplier("land.hills", land.hills)?,
            rugged: multiplier("land.rugged", land.rugged)?,
            rivers: multiplier("land.rivers", land.rivers)?,
            plateaus: multiplier("land.plateaus", land.plateaus)?,
        },
    })
}

/// `features` placed only in the planet's biome `biome`.
fn only_in(features: &Features, biome: u8) -> Features {
    let mut features = features.clone();
    let biome = Some(biome);
    for cover in &mut features.covers {
        cover.biome = biome;
    }
    if let Some(trees) = &mut features.trees {
        trees.biome = biome;
    }
    for veins in &mut features.veins {
        veins.biome = biome;
    }
    for pools in &mut features.pools {
        pools.biome = biome;
    }
    for rocks in &mut features.rocks {
        rocks.biome = biome;
    }
    if let Some(structures) = &mut features.structures {
        structures.biome = biome;
    }
    features
}

/// A planet's `biomes`, each filled in from the planet's `ground`.
fn planet_biomes(
    def: &PlanetBiomesDef,
    ground: Ground,
    namespace: &str,
    content: &Content,
) -> Result<Biomes, String> {
    let climate = (def.climate.iter())
        .map(|(name, n)| {
            if LAND_CLIMATE.contains(&name.as_str()) {
                return Err(format!(
                    "`climate.{name}`: `{name}` is the land's own; give the planet's another name"
                ));
            }
            Ok((
                name.clone(),
                noise(&format!("climate.{name}"), n.scale, n.octaves)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if climate.len() > MAX_CLIMATE {
        return Err(format!(
            "`climate` has {} noises: at most {MAX_CLIMATE}",
            climate.len()
        ));
    }
    if !def.blend.is_finite() || def.blend <= 0.0 || def.blend > MAX_BLEND {
        return Err(format!(
            "`blend` of {}: it's more than 0, at most {MAX_BLEND}",
            def.blend
        ));
    }
    if def.list.is_empty() || def.list.len() > MAX_BIOMES {
        return Err(format!("`list`: 1 to {MAX_BIOMES} biomes"));
    }
    if let Some(r) = &def.regions
        && !(1.0..=MAX_HEIGHT).contains(&r.elevation_scale)
    {
        return Err(format!(
            "`regions.elevation_scale` must be 1 to {MAX_HEIGHT}"
        ));
    }
    let axis = |name: &str| {
        (LAND_CLIMATE.iter().map(|n| n.to_string()))
            .chain(climate.iter().map(|(n, _)| n.clone()))
            .position(|n| n == name)
    };
    let list = (def.list.iter().enumerate())
        .map(|(i, biome)| {
            let at = |error: String| format!("`list` {}: {error}", i + 1);
            let id = qualify(biome, namespace).map_err(at)?;
            let biome = content
                .biomes
                .get(&id)
                .ok_or_else(|| at(format!("no biome `{id}`")))?;
            let ranges = (biome.climate.iter())
                .map(|(name, low, high)| {
                    let axis = axis(name).ok_or_else(|| {
                        at(format!(
                            "biome `{id}` is placed in `{name}`, which isn't in the planet's \
                             climate"
                        ))
                    })?;
                    if matches!(name.as_str(), "elevation" | "rugged") && def.regions.is_none() {
                        return Err(at(format!("biome {id} needs regions for {name}")));
                    }
                    let scale = match &def.regions {
                        Some(r) if name == "elevation" => r.elevation_scale,
                        _ => 1.0,
                    };
                    Ok((axis, low / scale, high / scale))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(PlanetBiome {
                name: biome.name.clone().unwrap_or_else(|| title_case(&id)),
                id,
                ranges,
                ground: Ground {
                    top: biome.top.unwrap_or(ground.top),
                    soil: biome.soil.unwrap_or(ground.soil),
                    depth: biome.depth.unwrap_or(ground.depth),
                    rock: ground.rock,
                    shore: biome.shore.unwrap_or(ground.shore),
                    bed: biome.bed.or(biome.shore).unwrap_or(ground.shore),
                },
                land: biome.land,
                features: only_in(&biome.features, i as u8),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let regions = if let Some(r) = &def.regions {
        noise("regions", r.scale, 1)?;
        for (key, value, max) in [
            ("warp", r.warp, r.scale),
            ("climate_weight", r.climate_weight, MAX_FACTOR),
            ("transition", r.transition, def.blend),
        ] {
            if !(0.0..=max).contains(&value) {
                return Err(format!("`regions.{key}` of {value}: expected 0 to {max}"));
            }
        }
        let mut bias = vec![None; list.len()];
        for (name, value) in &r.bias {
            let id = qualify(name, namespace)?;
            let index = list
                .iter()
                .position(|b| b.id == id)
                .ok_or_else(|| format!("regions.bias: {id} isn't listed on this planet"))?;
            if !(-MAX_BLEND..=MAX_BLEND).contains(value) || bias[index].replace(*value).is_some() {
                return Err(format!(
                    "regions.bias: use one value from -{MAX_BLEND} to {MAX_BLEND} for {id}"
                ));
            }
        }
        Some(Regions {
            scale: r.scale,
            warp: r.warp,
            climate_weight: r.climate_weight,
            elevation_scale: r.elevation_scale,
            transition: r.transition,
            bias: bias.into_iter().map(Option::unwrap_or_default).collect(),
        })
    } else {
        None
    };
    Ok(Biomes {
        regions,
        climate,
        blend: def.blend,
        list,
    })
}

/// The smallest and largest a cell pools are placed in may be, in
/// blocks.
pub const POOL_CELL: (i32, i32) = (16, 1024);
/// The most pools a cell may have.
pub const MAX_POOLS_PER_CELL: f32 = 16.0;

/// A `pools` placement of a `pool` feature.
fn bake_pools(
    feature: &FeatureChoiceDef,
    def: &PoolsPlacementDef,
    namespace: &str,
    content: &Content,
) -> Result<Pools, String> {
    let FeatureChoiceDef::One(feature) = feature else {
        return Err("a `pools` placement places one feature".into());
    };
    let id = qualify(feature, namespace)?;
    let pool = match content.feature(&id) {
        Some(Feature::Pool(pool)) => pool.clone(),
        Some(_) => {
            return Err(format!(
                "`{id}` isn't a `pool` feature, which a `pools` placement places"
            ));
        }
        None => return Err(format!("no feature `{id}`")),
    };
    let depth = def
        .depth
        .map(|depth| {
            let [low, high] = depth.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
            if low > high {
                return Err(format!(
                    "`placement.depth` of {low} to {high}: the first is the shallowest"
                ));
            }
            if high > MAX_VEIN_DEPTH {
                return Err(format!(
                    "`placement.depth` of {low} to {high}: it's within 0 to {MAX_VEIN_DEPTH}"
                ));
            }
            Ok((low, high))
        })
        .transpose()?;
    let cell = def.cell.min(POOL_CELL.1 as u32 + 1) as i32;
    if !(POOL_CELL.0..=POOL_CELL.1).contains(&cell) {
        return Err(format!(
            "`placement.cell` of {}: it's {} to {}",
            def.cell, POOL_CELL.0, POOL_CELL.1
        ));
    }
    if !(0.0..=MAX_POOLS_PER_CELL).contains(&def.count) {
        return Err(format!(
            "`placement.count` of {}: it's 0 to {MAX_POOLS_PER_CELL}",
            def.count
        ));
    }
    if def.clearing > MAX_VEIN_DEPTH as u32 {
        return Err(format!(
            "`placement.clearing` of {}: it's 0 to {MAX_VEIN_DEPTH}",
            def.clearing
        ));
    }
    let whole = def.count.floor();
    Ok(Pools {
        biome: None,
        pool,
        depth,
        cell,
        count: (whole as u32, ((def.count - whole) * 1000.0).round() as u64),
        clearing: def.clearing as i32,
    })
}

/// What a planet's or a biome's `features` place, baked.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Features {
    /// Its `surface` placements, in the order it lists them.
    pub covers: Vec<Cover>,
    pub trees: Option<Trees>,
    pub structures: Option<Structures>,
    /// Its `depth` placements, in the order it lists them.
    pub veins: Vec<Veins>,
    /// Its `pools` placements, in the order it lists them.
    pub pools: Vec<Pools>,
    /// Its `rocks` placements, in the order it lists them.
    pub rocks: Vec<Rocks>,
}

/// Bakes a list of placed features, from mod `namespace`.
fn bake_features(
    features: &[PlacedFeatureDef],
    namespace: &str,
    content: &Content,
) -> Result<Features, String> {
    let (mut trees, mut structures) = (None, None);
    let mut covers = Vec::new();
    let mut veins = Vec::new();
    let mut pools = Vec::new();
    let mut rocks = Vec::new();
    for (i, placed) in features.iter().enumerate() {
        let at = |error: String| format!("`features` {}: {error}", i + 1);
        match &placed.placement {
            PlacementDef::Surface(surface) => {
                covers.push(bake_cover(&placed.feature, surface, namespace, content).map_err(at)?);
            }
            PlacementDef::Cells(cells) => {
                if trees.is_some() {
                    return Err(at(
                        "the generator places one `cells` placement for now".into()
                    ));
                }
                let FeatureChoiceDef::Choices(grow) = &placed.feature else {
                    return Err(at(
                        "a `cells` placement chooses among features: give `feature` as a list of \
                         `{ feature, from, to }`"
                            .into(),
                    ));
                };
                trees = Some(bake_trees(cells, grow, namespace, content).map_err(at)?);
            }
            PlacementDef::Structures(placement) => {
                if structures.is_some() {
                    return Err(at(
                        "the generator places one `structures` placement for now".into(),
                    ));
                }
                let ids: Vec<&str> = match &placed.feature {
                    FeatureChoiceDef::One(id) => vec![id.as_str()],
                    FeatureChoiceDef::Choices(choices) => {
                        if choices.iter().any(|c| c.from.is_some() || c.to.is_some()) {
                            return Err(at(
                                "a `structures` placement picks among its features evenly: \
                                 leave out `from` and `to`"
                                    .into(),
                            ));
                        }
                        choices.iter().map(|c| c.feature.as_str()).collect()
                    }
                };
                structures =
                    Some(bake_structures(placement, &ids, namespace, content).map_err(at)?);
            }
            PlacementDef::Depth(placement) => {
                veins.push(bake_veins(&placed.feature, placement, namespace, content).map_err(at)?);
            }
            PlacementDef::Pools(placement) => {
                pools.push(bake_pools(&placed.feature, placement, namespace, content).map_err(at)?);
            }
            PlacementDef::Rocks(placement) => {
                rocks.push(bake_rocks(&placed.feature, placement, namespace, content).map_err(at)?);
            }
        }
    }
    if trees.is_none() && covers.iter().any(|cover: &Cover| !cover.kinds.is_empty()) {
        return Err(
            "a `surface` placement with a list of features goes by which trees grow there: \
             `features` needs a `cells` placement too"
                .into(),
        );
    }
    Ok(Features {
        covers,
        trees,
        structures,
        veins,
        pools,
        rocks,
    })
}

/// A `depth` placement of a `vein` feature.
fn bake_veins(
    feature: &FeatureChoiceDef,
    def: &DepthPlacementDef,
    namespace: &str,
    content: &Content,
) -> Result<Veins, String> {
    let FeatureChoiceDef::One(feature) = feature else {
        return Err("a `depth` placement places one feature".into());
    };
    let id = qualify(feature, namespace)?;
    let vein = match content.feature(&id) {
        Some(Feature::Vein(vein)) => vein.clone(),
        Some(_) => {
            return Err(format!(
                "`{id}` isn't a `vein` feature, which a `depth` placement places"
            ));
        }
        None => return Err(format!("no feature `{id}`")),
    };
    let [low, high] = def.depth.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
    if low > high {
        return Err(format!(
            "`placement.depth` of {low} to {high}: the first is the shallowest"
        ));
    }
    if high > MAX_VEIN_DEPTH {
        return Err(format!(
            "`placement.depth` of {low} to {high}: it's within 0 to {MAX_VEIN_DEPTH}"
        ));
    }
    let cell = def.cell.min(VEIN_CELL.1 as u32 + 1) as i32;
    if !(VEIN_CELL.0..=VEIN_CELL.1).contains(&cell) {
        return Err(format!(
            "`placement.cell` of {}: it's {} to {}",
            def.cell, VEIN_CELL.0, VEIN_CELL.1
        ));
    }
    if !(0.0..=MAX_VEINS_PER_CELL).contains(&def.count) {
        return Err(format!(
            "`placement.count` of {}: it's 0 to {MAX_VEINS_PER_CELL}",
            def.count
        ));
    }
    let whole = def.count.floor();
    if def.repeat_below && high - low + 1 < 16 {
        return Err("repeated vein bands must be at least 16 blocks tall".into());
    }
    Ok(Veins {
        repeat_below: def.repeat_below,
        contained: def.contained,
        vein,
        depth: (low, high),
        cell,
        count: (whole as u32, ((def.count - whole) * 1000.0).round() as u64),
        biome: None,
    })
}

/// A planet's `shape`.
fn bake_shape(def: &ShapeDef) -> Result<Shape, String> {
    match def {
        ShapeDef::Land(s) => bake_land(s).map(|land| Shape::Land(Box::new(land))),
        ShapeDef::Masses(s) => bake_masses(s).map(Shape::Masses),
    }
}

fn bake_land(s: &LandDef) -> Result<Land, String> {
    let overhangs = s
        .overhangs
        .as_ref()
        .map(|o| {
            let field = "shape.overhangs";
            if !(0.0..=MAX_OVERHANG).contains(&o.depth) {
                return Err(format!(
                    "`{field}.depth` of {}: it's 0 to {MAX_OVERHANG}",
                    o.depth
                ));
            }
            Ok(Overhangs {
                noise: noise3(field, o.scale, o.squash, o.octaves)?,
                depth: o.depth,
            })
        })
        .transpose()?;
    let cliffs = s
        .cliffs
        .as_ref()
        .map(|c| {
            let field = "shape.cliffs";
            if !(1.0..=MAX_STEP).contains(&c.step) {
                return Err(format!(
                    "`{field}.step` of {}: it's 1 to {MAX_STEP}",
                    c.step
                ));
            }
            if !(0.0..1.0).contains(&c.ledge) {
                return Err(format!("`{field}.ledge` of {}: it's 0 to under 1", c.ledge));
            }
            noise(field, c.scale, 1)?;
            Ok(Cliffs {
                step: c.step,
                ledge: c.ledge,
                scale: c.scale,
            })
        })
        .transpose()?;
    let caves = s.caves.as_ref().map(bake_caves).transpose()?;
    let share = |field: &str, value: f32| {
        if !(value > 0.0 && value <= 1.0) {
            return Err(format!("`{field}` of {value}: it's more than 0, at most 1"));
        }
        Ok(value)
    };
    let rivers = s
        .rivers
        .as_ref()
        .map(|r| {
            let at = "shape.rivers";
            let reach = height(&format!("{at}.reach"), r.reach)?;
            if reach <= 0.0 {
                return Err(format!("`{at}.reach` of {reach}: it's more than 0"));
            }
            Ok(Rivers {
                noise: noise(at, r.scale, r.octaves)?,
                width: share(&format!("{at}.width"), r.width)?,
                banks: share(&format!("{at}.banks"), r.banks)?,
                bed: height(&format!("{at}.bed"), r.bed)?,
                reach,
            })
        })
        .transpose()?;
    let plateaus = s
        .plateaus
        .as_ref()
        .map(|p| {
            let at = "shape.plateaus";
            if !(-1.0..=1.0).contains(&p.threshold) {
                return Err(format!("`{at}.threshold` of {}: it's -1 to 1", p.threshold));
            }
            let rise = height(&format!("{at}.height"), p.height)?;
            if rise <= 0.0 {
                return Err(format!("`{at}.height` of {rise}: it's more than 0"));
            }
            Ok(Plateaus {
                noise: noise(at, p.scale, p.octaves)?,
                threshold: p.threshold,
                edge: share(&format!("{at}.edge"), p.edge)?,
                height: rise,
            })
        })
        .transpose()?;
    let mut shelves = Vec::new();
    for shelf in &s.shelves {
        for axis in shelf.at {
            level("shape.shelves.at", axis)?;
        }
        shelves.push((
            IVec2::from_array(shelf.at).as_vec2(),
            height("shape.shelves.height", shelf.height)?,
            ring("shape.shelves.area", shelf.area)?,
        ));
    }
    Ok(Land {
        shelves,
        height: height("shape.height", s.height)?,
        hills: noise("shape.hills", s.hills.scale, s.hills.octaves)?,
        hill_height: height("shape.hills.height", s.hills.height)?,
        continents: noise("shape.continents", s.continents.scale, s.continents.octaves)?,
        continental_height: curve("shape.continents.height", &s.continents.height)?,
        mountains: curve("shape.continents.mountains", &s.continents.mountains)?,
        erosion: noise("shape.erosion", s.erosion.scale, s.erosion.octaves)?,
        ruggedness: curve("shape.erosion.ruggedness", &s.erosion.ruggedness)?,
        peaks: noise("shape.peaks", s.peaks.scale, s.peaks.octaves)?,
        peak_height: curve("shape.peaks.height", &s.peaks.height)?,
        rock_line: level("shape.rock_line", s.rock_line)?,
        cliff: height("shape.cliff", s.cliff)?,
        calm: s.calm.map(|calm| ring("shape.calm", calm)).transpose()?,
        overhangs,
        cliffs,
        caves,
        rivers,
        plateaus,
    })
}

fn bake_caves(c: &CavesDef) -> Result<Caves, String> {
    let field = "shape.caves";
    if !(1..=MAX_CAVE_DEPTH).contains(&c.depth) {
        return Err(format!(
            "`{field}.depth` of {}: it's 1 to {MAX_CAVE_DEPTH}",
            c.depth
        ));
    }
    let tunnels = c
        .tunnels
        .as_ref()
        .map(|t| {
            let at = "shape.caves.tunnels";
            if !(0.0..=1.0).contains(&t.width) {
                return Err(format!("`{at}.width` of {}: it's 0 to 1", t.width));
            }
            Ok((noise3(at, t.scale, t.squash, t.octaves)?, t.width))
        })
        .transpose()?;
    let caverns = c
        .caverns
        .as_ref()
        .map(|v| {
            let at = "shape.caves.caverns";
            if !(-1.0..=1.0).contains(&v.threshold) {
                return Err(format!("`{at}.threshold` of {}: it's -1 to 1", v.threshold));
            }
            if v.below > c.depth {
                return Err(format!(
                    "`{at}.below` of {}: it's 0 to the caves' `depth`, {}",
                    v.below, c.depth
                ));
            }
            Ok(Caverns {
                noise: noise3(at, v.scale, v.squash, v.octaves)?,
                threshold: v.threshold,
                below: v.below as i32,
            })
        })
        .transpose()?;
    Ok(Caves {
        depth: c.depth as i32,
        tunnels,
        caverns,
    })
}

fn bake_masses(s: &MassesDef) -> Result<Masses, String> {
    let field = "shape.density";
    let density = curve(field, &s.density)?;
    let (first, last) = (density[0], density[density.len() - 1]);
    if density.len() < 2 || first.y <= 1.0 || first.slope > 0.0 {
        return Err(format!(
            "`{field}`: the first knot's `y` is more than 1 and its slope 0 or less, so the \
             land is solid all the way down"
        ));
    }
    if last.y >= -1.0 || last.slope > 0.0 {
        return Err(format!(
            "`{field}`: the last knot's `y` is less than -1 and its slope 0 or less, so the \
             land is air all the way up"
        ));
    }
    if last.x - first.x > MAX_MASSES_SPAN {
        return Err(format!(
            "`{field}`: the first and last knots are {} blocks apart: at most {MAX_MASSES_SPAN}",
            last.x - first.x
        ));
    }
    let n = &s.noise;
    Ok(Masses {
        height: height("shape.height", s.height)?,
        noise: noise3("shape.noise", n.scale, n.squash, n.octaves)?,
        density,
    })
}

/// A `structures` placement of `structure` features `ids`, picked evenly.
fn bake_structures(
    def: &StructuresPlacementDef,
    ids: &[&str],
    namespace: &str,
    content: &Content,
) -> Result<Structures, String> {
    if !(0.0..=1.0).contains(&def.chance) {
        return Err(format!("`chance` of {}: it's 0 to 1", def.chance));
    }
    if ids.is_empty() {
        return Err("`feature` is an empty list".into());
    }
    let place = (ids.iter().enumerate())
        .map(|(i, feature)| {
            let at = |error: String| format!("`feature` {}: {error}", i + 1);
            let id = qualify(feature, namespace).map_err(at)?;
            let feature = match content.feature(&id) {
                Some(Feature::Structure(feature)) => feature.clone(),
                Some(_) => return Err(at(format!("`{id}` isn't a structure feature"))),
                None => return Err(at(format!("no feature `{id}`"))),
            };
            Ok((feature, 1))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let widest = (place.iter())
        .map(|(feature, _)| feature.structure.size.x.max(feature.structure.size.z))
        .max()
        .unwrap_or(0);
    let cell = def.cell as i32;
    if cell < widest || cell > MAX_STRUCTURE_CELL {
        return Err(format!(
            "`cell` of {cell}: it's from the widest structure ({widest}) to \
             {MAX_STRUCTURE_CELL}"
        ));
    }
    Ok(Structures {
        biome: None,
        cell,
        per_thousand: (def.chance * 1000.0).round() as u64,
        place,
    })
}

/// A `surface` placement of a `block` feature: the cover.
fn bake_cover(
    feature: &FeatureChoiceDef,
    def: &SurfaceDef,
    namespace: &str,
    content: &Content,
) -> Result<Cover, String> {
    if !(0.0..=1.0).contains(&def.chance) {
        return Err(format!("`placement.chance` of {}: it's 0 to 1", def.chance));
    }
    let states = |feature: &str| {
        let id = qualify(feature, namespace)?;
        match content.feature(&id) {
            Some(Feature::Block(blocks)) => Ok(blocks.clone()),
            Some(_) => Err(format!(
                "`{id}` isn't a `block` feature, which a `surface` placement places"
            )),
            None => Err(format!("no feature `{id}`")),
        }
    };
    let mut kinds = Vec::new();
    let blocks = match feature {
        FeatureChoiceDef::One(feature) => states(feature)?,
        FeatureChoiceDef::Choices(choices) if choices.is_empty() => {
            return Err("`feature` is empty: name a feature to place".into());
        }
        FeatureChoiceDef::Choices(choices) => {
            let mut blocks = Vec::new();
            for (i, choice) in choices.iter().enumerate() {
                let at = |error: String| format!("`feature` {}: {error}", i + 1);
                let states = states(&choice.feature).map_err(at)?;
                let (from, to) = pick_range(choice).map_err(at)?;
                let start = blocks.len();
                blocks.extend(states);
                kinds.push(CoverKind {
                    blocks: start..blocks.len(),
                    from,
                    to,
                });
            }
            blocks
        }
    };
    Ok(Cover {
        since_generator: def.since_generator,
        blocks,
        kinds,
        // The planet's grounds aren't known yet.
        on: Vec::new(),
        top_only: false,
        per_thousand: (def.chance * 1000.0).round() as u64,
        biome: None,
    })
}

/// Which blocks of `grounds` `cover` stands on (see [`Cover::on`]).
fn stood_on(
    cover: &Cover,
    grounds: &[Ground],
    strata: Option<&Strata>,
    content: &Content,
) -> Vec<BlockState> {
    let mut on: Vec<BlockState> = (grounds.iter())
        .flat_map(|ground| match cover.top_only {
            true => vec![ground.top],
            false => {
                let mut states = vec![ground.top, ground.shore];
                if let Some(strata) = strata {
                    states.extend(
                        strata
                            .materials
                            .iter()
                            .map(|(_, table)| table[ground.rock.0 as usize]),
                    );
                } else {
                    states.push(ground.rock);
                }
                states
            }
        })
        .filter(|&ground| (cover.blocks.iter()).all(|&block| content.supports(block, ground)))
        .collect();
    on.sort_unstable();
    on.dedup();
    on
}

/// The picks a choice of feature is for: from the first (included) to the
/// second.
fn pick_range(choice: &GrowDef) -> Result<(f32, f32), String> {
    for (name, bound) in [("from", choice.from), ("to", choice.to)] {
        if bound.is_some_and(|bound| !bound.is_finite()) {
            return Err(format!("`{name}` isn't a number"));
        }
    }
    let from = choice.from.unwrap_or(f32::NEG_INFINITY);
    let to = choice.to.unwrap_or(f32::INFINITY);
    if from >= to {
        return Err(format!("`from` {from} isn't below `to` {to}"));
    }
    Ok((from, to))
}

fn bake_trees(
    def: &CellsDef,
    grow: &[GrowDef],
    namespace: &str,
    content: &Content,
) -> Result<Trees, String> {
    let cell = def.cell.min(MAX_CELL as u32 + 1) as i32;
    if !(2..=MAX_CELL).contains(&cell) {
        return Err(format!(
            "`placement.cell` of {}: it's 2 to {MAX_CELL}",
            def.cell
        ));
    }
    if grow.is_empty() {
        return Err("`feature` is empty: name a tree to grow".into());
    }
    if !def.kinds.altitude.is_finite() || def.kinds.altitude <= 0.0 {
        return Err(format!(
            "`placement.kinds.altitude` of {}: it's more than 0",
            def.kinds.altitude
        ));
    }
    let grow = (grow.iter().enumerate())
        .map(|(i, grow)| {
            let at = |error: String| format!("`feature` {}: {error}", i + 1);
            let id = qualify(&grow.feature, namespace).map_err(at)?;
            let tree = match content.feature(&id) {
                Some(Feature::Tree(tree)) => tree.clone(),
                Some(_) => return Err(at(format!("`{id}` isn't a tree"))),
                None => return Err(at(format!("no feature `{id}`"))),
            };
            let (from, to) = pick_range(grow).map_err(at)?;
            Ok(Grow { tree, from, to })
        })
        .collect::<Result<_, String>>()?;
    Ok(Trees {
        cell,
        forests: noise("placement.forests", def.forests.scale, def.forests.octaves)?,
        chance: curve("placement.forests.chance", &def.forests.chance)?,
        clearing: def
            .clearing
            .map(|clearing| ring("placement.clearing", clearing))
            .transpose()?,
        kinds: noise("placement.kinds", def.kinds.scale, def.kinds.octaves)?,
        altitude: def.kinds.altitude,
        strays: def.strays.into(),
        grow,
        biome: None,
    })
}

/// `value`, if it's a number no further from 0 than [`MAX_HEIGHT`].
fn height(field: &str, value: f32) -> Result<f32, String> {
    if !value.is_finite() || value.abs() > MAX_HEIGHT {
        return Err(format!(
            "`{field}` of {value}: it's a number from -{MAX_HEIGHT} to {MAX_HEIGHT}"
        ));
    }
    Ok(value)
}

/// `value`, if it's no further from 0 than [`MAX_HEIGHT`].
fn level(field: &str, value: i32) -> Result<i32, String> {
    let max = MAX_HEIGHT as i32;
    if !(-max..=max).contains(&value) {
        return Err(format!("`{field}` of {value}: it's -{max} to {max}"));
    }
    Ok(value)
}

/// A noise, if its numbers make one.
fn noise(field: &str, scale: f32, octaves: u32) -> Result<Noise, String> {
    if !(1.0..=MAX_HEIGHT).contains(&scale) {
        return Err(format!(
            "`{field}.scale` of {scale}: it's 1 to {MAX_HEIGHT}"
        ));
    }
    if !(1..=MAX_OCTAVES).contains(&octaves) {
        return Err(format!(
            "`{field}.octaves` of {octaves}: it's 1 to {MAX_OCTAVES}"
        ));
    }
    Ok(Noise { scale, octaves })
}

/// A spline's knots, if there's one, their numbers are in range and
/// they're in order.
fn noise3(field: &str, scale: f32, squash: f32, octaves: u32) -> Result<Noise3, String> {
    let Noise { scale, octaves } = noise(field, scale, octaves)?;
    if !(1.0 / MAX_SQUASH..=MAX_SQUASH).contains(&squash) {
        return Err(format!(
            "`{field}.squash` of {squash}: it's 1/{MAX_SQUASH} to {MAX_SQUASH}"
        ));
    }
    Ok(Noise3 {
        scale,
        squash,
        octaves,
    })
}

fn curve(field: &str, knots: &[KnotDef]) -> Result<Vec<Knot>, String> {
    if knots.is_empty() {
        return Err(format!("`{field}` has no knots"));
    }
    for knot in knots {
        for (name, value) in ["x", "y", "slope"].into_iter().zip(knot) {
            if !value.is_finite() || value.abs() > MAX_HEIGHT {
                return Err(format!(
                    "`{field}`: a knot's `{name}` of {value}: it's a number from -{MAX_HEIGHT} to {MAX_HEIGHT}"
                ));
            }
        }
    }
    if !knots.windows(2).all(|pair| pair[0][0] < pair[1][0]) {
        return Err(format!("`{field}`: the knots go in order of x, each once"));
    }
    Ok(knots
        .iter()
        .map(|&[x, y, slope]| Knot { x, y, slope })
        .collect())
}

fn ring(field: &str, def: RingDef) -> Result<Ring, String> {
    let fine = |value: f32| value.is_finite() && value <= MAX_HEIGHT;
    if !fine(def.radius) || !fine(def.edge) || def.radius < 0.0 || def.edge <= 0.0 {
        return Err(format!(
            "`{field}`: `radius` is 0 or more, and `edge` more than 0"
        ));
    }
    Ok(Ring {
        radius: def.radius,
        edge: def.edge,
    })
}

/// A planet's music, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Music {
    /// Seconds of silence between tracks, at least and at most.
    pub silence: (f32, f32),
    pub tracks: Vec<Track>,
}

/// One of a planet's music tracks, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The sound it plays, by its index in [`Content::sounds`].
    pub sound: u32,
    /// Qualified biome ids for music. An empty list allows any location.
    pub biomes: Vec<String>,
    /// Where and when it may play.
    pub when: super::hazard::AtmosphereWhen,
}

/// The block a planet's `grave` names, in its default state: one that
/// holds what a player carried.
fn grave_block(grave: &str, namespace: &str, content: &Content) -> Result<BlockState, String> {
    let id = qualify(grave, namespace)?;
    let block = (content.block(&id)).ok_or_else(|| format!("no block `{id}`"))?;
    if !block.grave {
        return Err(format!("`{id}` isn't a gravestone: it has no `grave`"));
    }
    Ok(block.default_state())
}

/// Bakes a planet's `music`, from mod `namespace`; the sounds must be
/// loaded.
fn bake_music(def: &MusicDef, namespace: &str, content: &Content) -> Result<Music, String> {
    let [least, most] = def.silence;
    if !(least.is_finite() && most.is_finite() && 0.0 <= least && least <= most) {
        return Err(format!(
            "`music.silence` must be seconds, the first no more than the second, not [{least}, {most}]"
        ));
    }
    let tracks = (def.tracks.iter().enumerate())
        .map(|(i, track)| {
            let field = format!("music.tracks[{i}]");
            let id = qualify(&track.sound, namespace)
                .map_err(|error| format!("`{field}.sound`: {error}"))?;
            let sound =
                (content.sound(&id)).ok_or_else(|| format!("`{field}.sound`: no sound `{id}`"))?;
            super::hazard::check_when(&format!("{field}.when"), &track.when)?;
            let biomes = track
                .biomes
                .iter()
                .enumerate()
                .map(|(j, biome)| {
                    let at = |error: String| format!("`{field}.biomes[{j}]`: {error}");
                    let id = qualify(biome, namespace).map_err(at)?;
                    if !content.biomes.contains_key(&id) {
                        return Err(at(format!("no biome `{id}`")));
                    }
                    Ok(id)
                })
                .collect::<Result<_, String>>()?;
            Ok(Track {
                sound,
                biomes,
                when: track.when,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Music {
        silence: (least, most),
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use crate::{
        content::{block, block_with, fixture, grass},
        testing::test_mods,
    };

    use super::*;

    /// The test mods' planet, its references qualified to work from
    /// another mod, with `field` (a line of it, by its indentation and
    /// name) replaced by `value`.
    fn planet_with(field: &str, value: &str) -> String {
        let text = std::fs::read_to_string(
            crate::content::assets_dir().join("test-mods/fixture/planets/home.json5"),
        )
        .unwrap();
        let mut text = text.replace(r#"block: ""#, r#"block: "fixture:"#);
        text = text.replace(r#"feature: ""#, r#"feature: "fixture:"#);
        for property in ["soil", "wood"] {
            text = text.replace(
                &format!(r#"{property}: ""#),
                &format!(r#"{property}: "fixture:"#),
            );
        }
        let text = text
            .replace(r#"turf: "grass""#, r#"turf: "fixture:grass""#)
            .replace(r#"kit: ""#, r#"kit: "fixture:"#)
            .replace(r#"grave: ""#, r#"grave: "fixture:"#)
            .replace(r#"player: ""#, r#"player: "fixture:"#)
            .replace(r#"cracks: ""#, r#"cracks: "fixture:"#)
            .replace(r#"sound: ""#, r#"sound: "fixture:"#)
            .replace(r#"planet: ""#, r#"planet: "fixture:"#);
        let start = text
            .find(&format!("{field}: "))
            .unwrap_or_else(|| panic!("no `{field}`"));
        let end = start + text[start..].find('\n').unwrap();
        format!("{}{field}: {value},{}", &text[..start], &text[end..])
    }

    fn load(text: &str) -> Content {
        Content::from_mods(test_mods(&[("planets/mine.json5", text)]))
    }

    fn fixture_galleries() -> crate::content::schema::GalleriesDef {
        let text = std::fs::read_to_string(
            crate::content::assets_dir().join("test-mods/fixture/planets/underground.json5"),
        )
        .unwrap();
        let def: PlanetDef = json5::from_str(&text).unwrap();
        def.galleries.unwrap()
    }

    #[test]
    fn galleries_accept_more_than_sixteen_habitats_but_need_one() {
        let mut galleries = fixture_galleries();
        let ground = fixture().planet().unwrap().ground;
        galleries.habitats.resize(17, galleries.habitats[0].clone());
        let baked = bake_galleries(&galleries, fixture(), "fixture", ground).unwrap();
        assert_eq!(baked.habitats.len(), 17);

        galleries.habitats.clear();
        let error = bake_galleries(&galleries, fixture(), "fixture", ground).unwrap_err();
        assert!(error.contains("at least one habitat"));
    }

    #[test]
    fn only_gallery_fringe_can_require_a_specific_substrate() {
        let ground = fixture().planet().unwrap().ground;
        let galleries = &mut fixture_galleries();
        let bake = |g: &crate::content::schema::GalleriesDef| {
            bake_galleries(g, fixture(), "fixture", ground)
        };
        bake(galleries).unwrap();
        // A mushroom stands on rock and the bank but not on sandy soil.
        let h = &mut galleries.habitats[0];
        h.plant = h.fringe.clone();
        assert!(bake(galleries).unwrap_err().contains("any solid support"));
    }

    #[test]
    fn the_fixture_planet_names_its_blocks_and_trees() {
        let planet = fixture().planet().unwrap();
        assert_eq!(planet.id, "fixture:home");
        assert_eq!(planet.ground.top, grass());
        assert_eq!(planet.ground.rock, block("stone"));
        assert_eq!(planet.sea.fluid, block("water"));
        assert_eq!(planet.covers[0].per_thousand, 80);
        assert_eq!(planet.sky.day, Some(1200 * 20));
        assert_eq!(planet.sky.start_ticks(), 600 * 20, "noon");
        let trees = planet.trees.as_ref().unwrap();
        assert_eq!(trees.reach(), 3);
        let spruce = [("wood", "fixture:spruce"), ("axis", "y")];
        assert!(
            trees
                .grow
                .iter()
                .any(|grow| grow.tree.log == block_with("log", &spruce))
        );
    }

    /// The test mods' planet with `features` for its list.
    fn planet_with_features(features: &str) -> String {
        let text = planet_with("    rock", r#"{ block: "fixture:stone" }"#);
        let start = text.find("  features: [").unwrap();
        let end = start + text[start..].find("\n  ],").unwrap() + "\n  ],".len();
        format!("{}  features: {features},{}", &text[..start], &text[end..])
    }

    #[test]
    fn the_fixture_planet_places_its_veins() {
        let planet = fixture().planet().unwrap();
        let [coal, iron] = &planet.veins[..] else {
            panic!("{:?}", planet.veins);
        };
        assert_eq!(coal.vein.id, "fixture:coal_ore");
        assert_eq!(coal.depth, (6, 40));
        assert_eq!((coal.cell, coal.count), (16, (3, 0)));
        assert_eq!(iron.count, (2, 500));
        assert_eq!(
            iron.vein.block,
            block_with("stone", &[("ore", "fixture:iron")])
        );
        // Plain rock, not ore.
        assert!(iron.vein.replaces(block("stone")));
        assert!(!iron.vein.replaces(coal.vein.block));
        assert!(!iron.vein.replaces(block("soil")));
    }

    #[test]
    fn a_bad_depth_placement_fails_naming_what_is_wrong() {
        let placed = |feature: &str, placement: &str| {
            format!(r#"[{{ feature: "{feature}", placement: {{ type: "depth", {placement} }} }}]"#)
        };
        let ok = "depth: [4, 8], cell: 16, count: 1";
        for (features, error) in [
            (
                placed("fixture:tuft", ok),
                "`features` 1: `fixture:tuft` isn't a `vein` feature, which a `depth` placement places",
            ),
            (
                placed("fixture:nothing", ok),
                "`features` 1: no feature `fixture:nothing`",
            ),
            (
                placed("fixture:iron_ore", "depth: [8, 4], cell: 16, count: 1"),
                "`features` 1: `placement.depth` of 8 to 4: the first is the shallowest",
            ),
            (
                placed("fixture:iron_ore", "depth: [0, 5000], cell: 16, count: 1"),
                "`features` 1: `placement.depth` of 0 to 5000: it's within 0 to 4096",
            ),
            (
                placed("fixture:iron_ore", "depth: [4, 8], cell: 2, count: 1"),
                "`features` 1: `placement.cell` of 2: it's 4 to 256",
            ),
            (
                placed("fixture:iron_ore", "depth: [4, 8], cell: 16, count: 65"),
                "`features` 1: `placement.count` of 65: it's 0 to 64",
            ),
        ] {
            let content = load(&planet_with_features(&features));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{features}: {:#?}",
                content.errors
            );
        }
    }

    #[test]
    fn a_bad_vein_fails_naming_what_is_wrong() {
        let vein = |size: &str, replaces: &str| {
            format!(
                r#"{{ type: "vein", block: {{ block: "fixture:stone" }}, size: {size}, replaces: {replaces} }}"#
            )
        };
        for (text, error) in [
            (
                vein("[4, 2]", r#""fixture:stone""#),
                "`size` of 4 to 2: the first is the lowest",
            ),
            (
                vein("[0, 2]", r#""fixture:stone""#),
                "`size` of 0 to 2: it's within 1 to 64",
            ),
            (
                vein("[1, 65]", r#""fixture:stone""#),
                "`size` of 1 to 65: it's within 1 to 64",
            ),
            (vein("[1, 2]", r#""fixture:nothing""#), "`replaces`: "),
            (
                vein("[1, 2]", r#"{ not: "fixture:stone" }"#),
                "`replaces` matches `air`: a vein goes only into blocks, not air or fluids",
            ),
            (
                vein("[1, 2]", r#"["fixture:stone", "fixture:water"]"#),
                "`replaces` matches `fixture:water`: a vein goes only into blocks, not air or fluids",
            ),
        ] {
            let content = Content::from_mods(test_mods(&[("features/mine.json5", &text)]));
            assert!(
                content.errors.iter().any(|e| e.contains(error)),
                "{text}: {:#?}",
                content.errors
            );
            assert!(content.feature("test:mine").is_none());
        }
    }

    #[test]
    fn a_bad_pools_placement_fails_naming_what_is_wrong() {
        let placed = |feature: &str, placement: &str| {
            format!(r#"[{{ feature: "{feature}", placement: {{ type: "pools", {placement} }} }}]"#)
        };
        let ok = "cell: 32, count: 1";
        for (features, error) in [
            (
                placed("fixture:iron_ore", ok),
                "`features` 1: `fixture:iron_ore` isn't a `pool` feature, which a `pools` placement places",
            ),
            (
                placed("fixture:nothing", ok),
                "`features` 1: no feature `fixture:nothing`",
            ),
            (
                placed("fixture:lava_pocket", "depth: [8, 4], cell: 32, count: 1"),
                "`features` 1: `placement.depth` of 8 to 4: the first is the shallowest",
            ),
            (
                placed(
                    "fixture:lava_pocket",
                    "depth: [0, 5000], cell: 32, count: 1",
                ),
                "`features` 1: `placement.depth` of 0 to 5000: it's within 0 to 4096",
            ),
            (
                placed("fixture:lava_pool", "cell: 8, count: 1"),
                "`features` 1: `placement.cell` of 8: it's 16 to 1024",
            ),
            (
                placed("fixture:lava_pool", "cell: 32, count: 17"),
                "`features` 1: `placement.count` of 17: it's 0 to 16",
            ),
            (
                placed("fixture:lava_pool", "cell: 32, count: 1, clearing: 5000"),
                "`features` 1: `placement.clearing` of 5000: it's 0 to 4096",
            ),
        ] {
            let content = load(&planet_with_features(&features));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{features}: {:#?}",
                content.errors
            );
        }
    }

    #[test]
    fn a_bad_pool_fails_naming_what_is_wrong() {
        let pool = |fluid: &str, rim: &str, numbers: &str| {
            format!(
                r#"{{ type: "pool", fluid: {{ block: "{fluid}" }}, rim: {{ block: "{rim}" }}, {numbers} }}"#
            )
        };
        let ok = "size: [2, 4], depth: [1, 3]";
        for (text, error) in [
            (
                pool("fixture:stone", "fixture:stone", ok),
                "`fluid`: block `fixture:stone` isn't a fluid",
            ),
            (
                pool("fixture:lava", "fixture:water", ok),
                "`rim`: `fixture:water` doesn't close a pool: it's air or a fluid",
            ),
            (
                pool(
                    "fixture:lava",
                    "fixture:stone",
                    "size: [0, 4], depth: [1, 3]",
                ),
                "`size` of 0 to 4: it's within 1 to 8",
            ),
            (
                pool(
                    "fixture:lava",
                    "fixture:stone",
                    "size: [2, 4], depth: [3, 1]",
                ),
                "`depth` of 3 to 1: the first is the lowest",
            ),
            (
                pool(
                    "fixture:lava",
                    "fixture:stone",
                    "size: [2, 4], depth: [1, 9]",
                ),
                "`depth` of 1 to 9: it's within 1 to 8",
            ),
            (
                pool(
                    "fixture:lava",
                    "fixture:stone",
                    "size: [2, 4], depth: [1, 3], lobes: [1, 7]",
                ),
                "`lobes` of 1 to 7: it's within 1 to 6",
            ),
            (
                pool(
                    "fixture:lava",
                    "fixture:stone",
                    "size: [2, 4], depth: [1, 3], gap: [0, 9]",
                ),
                "`gap` of 0 to 9: it's within 0 to 8",
            ),
            (
                pool("fixture:lava", "fixture:stone", &format!("{ok}, fill: 0")),
                "`fill` of 0: it's more than 0, up to 1",
            ),
            (
                pool("fixture:lava", "fixture:stone", &format!("{ok}, fill: 1.5")),
                "`fill` of 1.5: it's more than 0, up to 1",
            ),
        ] {
            let content = Content::from_mods(test_mods(&[("features/mine.json5", &text)]));
            assert!(
                content.errors.iter().any(|e| e.contains(error)),
                "{text}: {:#?}",
                content.errors
            );
            assert!(content.feature("test:mine").is_none());
        }
    }

    /// A sea's and a pool's `fill` is baked to thousandths, full where it's
    /// left out, and a sea's is checked as a pool's is.
    #[test]
    fn a_fill_is_how_full_a_surface_starts() {
        let planet = |id: &str| fixture().planets.iter().find(|p| p.id == id).unwrap();
        let (home, pools) = (planet("fixture:home"), planet("fixture:pools"));
        assert_eq!((home.sea.fill, pools.sea.fill), (FULL_FLUID, 875));
        assert_eq!((home.sea.surface(), pools.sea.surface()), (12_000, 11_875));
        assert!(pools.pools.iter().all(|pools| pools.pool.fill == 875));
        let text = planet_with_features("[]");
        assert!(text.contains("area: 16777216,"));
        for bad in ["0", "-0.5", "1.01", "NaN"] {
            let fill = format!("area: 16777216, fill: {bad},");
            let content = load(&text.replace("area: 16777216,", &fill));
            assert!(
                content
                    .errors
                    .iter()
                    .any(|e| e.contains("`sea`: `fill` of ")),
                "{bad}: {:#?}",
                content.errors
            );
        }
    }

    #[test]
    fn a_bad_rock_fails_naming_what_is_wrong() {
        let rock = |block: &str, numbers: &str| {
            format!(
                r#"{{ type: "rock", block: {{ block: "{block}" }}, form: "spire", {numbers} }}"#
            )
        };
        let ok = "size: [1, 3], height: [4, 8]";
        for (text, error) in [
            (
                rock("fixture:water", ok),
                "`block`: `fixture:water` isn't solid: a rock formation is made of a block, not air or a fluid",
            ),
            (
                rock("fixture:stone", "size: [0, 3], height: [4, 8]"),
                "`size` of 0 to 3: it's within 1 to 8",
            ),
            (
                rock("fixture:stone", "size: [1, 3], height: [4, 25]"),
                "`height` of 4 to 25: it's within 1 to 24",
            ),
            (
                rock("fixture:stone", "size: [1, 3], height: [8, 4]"),
                "`height` of 8 to 4: the first is the lowest",
            ),
            (
                rock("fixture:stone", "size: [1, 3], height: [4, 8], rough: 1.5"),
                "`rough` of 1.5: it's 0 to 1",
            ),
        ] {
            let content = Content::from_mods(test_mods(&[("features/mine.json5", &text)]));
            assert!(
                content.errors.iter().any(|e| e.contains(error)),
                "{text}: {:#?}",
                content.errors
            );
            assert!(content.feature("test:mine").is_none());
        }
        let placed = |feature: &str, placement: &str| {
            format!(r#"[{{ feature: "{feature}", placement: {{ type: "rocks", {placement} }} }}]"#)
        };
        for (features, error) in [
            (
                placed("fixture:lava_pool", "cell: 32, count: 1"),
                "`features` 1: `fixture:lava_pool` isn't a `rock` feature, which a `rocks` placement places",
            ),
            (
                placed("fixture:rock_spire", "cell: 8, count: 1"),
                "`features` 1: `placement.cell` of 8: it's 16 to 1024",
            ),
            (
                placed("fixture:rock_spire", "cell: 32, count: 17"),
                "`features` 1: `placement.count` of 17: it's 0 to 16",
            ),
        ] {
            let content = load(&planet_with_features(&features));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{features}: {:#?}",
                content.errors
            );
        }
    }

    /// The fixture's planet with `shape` in place of its own.
    fn planet_shaped(shape: &str) -> String {
        let text = planet_with("    rock", r#"{ block: "fixture:stone" }"#);
        let (start, end) = (
            text.find("  shape: {").unwrap(),
            text.find("  features:").unwrap(),
        );
        format!("{}  shape: {shape},\n{}", &text[..start], &text[end..])
    }

    /// Both generators' shapes load, with their overhangs, cliffs and
    /// curves; numbers out of range are errors naming the field.
    #[test]
    fn shapes_are_checked() {
        let land = |extra: &str| {
            let text = planet_with("    rock", r#"{ block: "fixture:stone" }"#);
            text.replacen(
                "    cliff: 4.5,\n",
                &format!("    cliff: 4.5,\n    {extra}\n"),
                1,
            )
        };
        let content = load(&land(
            "overhangs: { scale: 40, squash: 4, octaves: 3, depth: 20 }, cliffs: { step: 14, \
             ledge: 0.8, scale: 160 },",
        ));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let mine = content
            .planets
            .iter()
            .find(|p| p.id == "test:mine")
            .unwrap();
        let shape = mine.shape.land().unwrap();
        assert_eq!(shape.overhangs.unwrap().depth, 20.0);
        assert_eq!(shape.overhangs.unwrap().noise.squash, 4.0);
        assert_eq!(shape.cliffs.unwrap().ledge, 0.8);
        let base = Content::load(crate::content::MODS_DIR);
        let caves = base.planet().unwrap().shape.land().unwrap().caves.unwrap();
        assert!(caves.depth > 0 && caves.tunnels.is_some() && caves.caverns.is_some());
        let masses = "{ type: \"masses\", height: 30, noise: { scale: 72, squash: 1.6, octaves: 4 }, \
                      density: [[0, 1.5, 0], [60, 0, -0.01], [170, -1.2, 0]] }";
        let content = load(&planet_shaped(masses));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let mine = content
            .planets
            .iter()
            .find(|p| p.id == "test:mine")
            .unwrap();
        assert!(matches!(&mine.shape, Shape::Masses(m) if m.density.len() == 3));
        assert_eq!(mine.shape.height(), 30.0);
        for (text, error) in [
            (
                land("overhangs: { scale: 40, squash: 4, octaves: 3, depth: 300 },"),
                "`shape.overhangs.depth` of 300: it's 0 to 256",
            ),
            (
                land("overhangs: { scale: 40, squash: 0, octaves: 3, depth: 3 },"),
                "`shape.overhangs.squash` of 0: it's 1/64 to 64",
            ),
            (
                land("cliffs: { step: 14, ledge: 1, scale: 160 },"),
                "`shape.cliffs.ledge` of 1: it's 0 to under 1",
            ),
            (
                land("cliffs: { step: 0.5, ledge: 0.5, scale: 160 },"),
                "`shape.cliffs.step` of 0.5: it's 1 to 1024",
            ),
            (
                land("caves: { depth: 0 },"),
                "`shape.caves.depth` of 0: it's 1 to 1024",
            ),
            (
                land(
                    "caves: { depth: 50, tunnels: { scale: 40, squash: 1, octaves: 2, width: 2 } },",
                ),
                "`shape.caves.tunnels.width` of 2: it's 0 to 1",
            ),
            (
                land(
                    "caves: { depth: 50, caverns: { scale: 40, squash: 1, octaves: 2, threshold: 0.5, \
                     below: 60 } },",
                ),
                "`shape.caves.caverns.below` of 60: it's 0 to the caves' `depth`, 50",
            ),
            (
                planet_shaped(&masses.replace("[0, 1.5, 0]", "[0, 1, 0]")),
                "the first knot's `y` is more than 1 and its slope 0 or less, so the land is \
                 solid all the way down",
            ),
            (
                planet_shaped(&masses.replace("[170, -1.2, 0]", "[170, -1.2, 0.1]")),
                "the last knot's `y` is less than -1 and its slope 0 or less, so the land is air \
                 all the way up",
            ),
            (
                planet_shaped(&masses.replace("[170, -1.2, 0]", "[9000, -1.2, 0]")),
                "the first and last knots are 9000 blocks apart: at most 4096",
            ),
        ] {
            let content = load(&text);
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{error}: {:#?}",
                content.errors
            );
        }
    }

    /// The world is on the planet it names, by id, whatever loads after:
    /// the first loaded until it says. A value with no mod is the
    /// planet's mod's.
    #[test]
    fn a_world_names_its_planet() {
        let mut content = load(&planet_with("    rock", r#"{ block: "fixture:soil" }"#));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(content.planets.len(), fixture().planets.len() + 1);
        assert_eq!(content.planet().unwrap().id, "fixture:home");
        content.set_planet("test:mine").unwrap();
        let planet = content.planet().unwrap();
        assert_eq!(planet.id, "test:mine");
        assert_eq!(planet.ground.rock, block("soil"));
        // Its kit and cracks go with it.
        assert_eq!(content.kit(), fixture().kit());
        assert_eq!(content.cracks, fixture().cracks);
        assert!(content.set_planet("test:nowhere").is_err());
        assert_eq!(content.planet().unwrap().id, "test:mine");
    }

    /// Players play by the rules of the world's planet's player.
    #[test]
    fn the_worlds_planet_picks_the_player() {
        let mut content = Content::from_mods(test_mods(&[
            ("planets/mine.json5", &planet_with("  player", r#""moth""#)),
            (
                "players/moth.json5",
                "{ health: { max: 5 }, max_weight: 10, reach: 4, jump: { height: 1, rise: 0.3 },
                   hand: { damage: 0.1, interval: 1 } }",
            ),
        ]));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(content.player_rules(), fixture().player_rules());
        content.set_planet("test:mine").unwrap();
        assert_eq!(content.player_rules().reach, 4.0);
        content.set_planet("fixture:home").unwrap();
        assert_eq!(content.player_rules(), fixture().player_rules());
    }

    /// A planet naming a kit, player or cracks that aren't there is an
    /// error, and the planet doesn't load; so is one naming no player.
    #[test]
    fn a_planet_names_a_kit_a_player_and_cracks_that_are_there() {
        for (field, error) in [
            ("  kit", "`kit`: no kit `test:nope`"),
            ("  player", "`player`: no player `test:nope`"),
            ("  cracks", "`cracks`: no cracks `test:nope`"),
        ] {
            let content = load(&planet_with(field, r#""nope""#));
            let errors = content.errors.join("\n");
            assert!(errors.contains(error), "{errors}");
            assert!(content.planets.iter().all(|p| p.id != "test:mine"));
        }
        let without = planet_with("  player", "null").replace("  player: null,", "");
        let content = load(&without);
        let errors = content.errors.join("\n");
        assert!(errors.contains("missing field `player`"), "{errors}");
        assert!(content.planets.iter().all(|p| p.id != "test:mine"));
    }

    /// A planet's `grave` is a block that can hold what a player carried;
    /// a planet with none has no gravestone, whatever the mods define.
    #[test]
    fn a_planet_names_its_gravestone() {
        assert_eq!(fixture().grave(), Some(block("gravestone")));
        for (grave, error) in [
            (r#""nope""#, "`grave`: no block `test:nope`"),
            (
                r#""fixture:stone""#,
                "`grave`: `fixture:stone` isn't a gravestone: it has no `grave`",
            ),
        ] {
            let content = load(&planet_with("  grave", grave));
            let errors = content.errors.join("\n");
            assert!(errors.contains(error), "{errors}");
            assert!(content.planets.iter().all(|p| p.id != "test:mine"));
        }
        let mut content = load(&planet_with("  grave", "null"));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content.set_planet("test:mine").unwrap();
        assert_eq!(content.grave(), None);
    }

    /// Damaged blocks mend as the planet says, and not at all if it doesn't.
    #[test]
    fn a_planet_says_how_blocks_mend() {
        let home = fixture().mending().unwrap();
        assert_eq!((home.delay, home.time), (200, 1200));
        for (mending, error) in [
            (
                "{ delay: 0.5, time: 60 }",
                "`mending`: `delay` must be from 1 to 86400, not 0.5",
            ),
            (
                "{ delay: 10, time: 0 }",
                "`mending`: `time` must be more than 0, and at most 86400, not 0",
            ),
            (
                "{ delay: 10, time: 100000 }",
                "`mending`: `time` must be more than 0, and at most 86400, not 100000",
            ),
        ] {
            let errors = load(&planet_with("  mending", mending)).errors.join("\n");
            assert!(errors.contains(error), "{errors}");
        }
        let mut content = load(&planet_with("  mending", "null"));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content.set_planet("test:mine").unwrap();
        assert_eq!(content.mending(), None);
    }

    /// Where a planet is for ships is within bounds, and it's called by its
    /// id unless it says.
    #[test]
    fn a_planet_may_have_a_place_in_space() {
        let with = |fields: &str| {
            load(&planet_with(
                "  player",
                &format!("\"fixture:human\",\n  {fields}"),
            ))
        };
        let mine = |content: &Content| {
            let planet = content.planets.iter().find(|p| p.id == "test:mine");
            planet.map(|planet| (planet.name.clone(), planet.space))
        };
        let space = Space {
            landing: IVec3::ZERO,
            radius: 12,
            flight_seconds: 3.0,
            orbit: 3.5,
            climb: 0.0,
        };
        let content = with("name: \"My World\"");
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(mine(&content).unwrap().0, "My World");
        assert_eq!(mine(&with("gravity: 1")).unwrap().0, "Mine");
        for (space, field) in [
            (
                "{ landing: [0,0,0], radius: 25, flight_seconds: 3, orbit: 1, climb: 2 }",
                "radius",
            ),
            (
                "{ landing: [0,0,0], radius: 12, flight_seconds: 0, orbit: 1, climb: 2 }",
                "flight_seconds",
            ),
            (
                "{ landing: [0,0,0], radius: 12, flight_seconds: 3, orbit: -1, climb: 2 }",
                "orbit",
            ),
            (
                "{ landing: [0,0,0], radius: 12, flight_seconds: 3, orbit: 1, climb: 10001 }",
                "climb",
            ),
        ] {
            let error = bake_space(json5::from_str(space).unwrap()).unwrap_err();
            assert!(
                error.contains(&format!("`space.{field}` must be")),
                "{error}"
            );
        }
        let def = json5::from_str(
            "{ landing: [0,0,0], radius: 12, flight_seconds: 3, orbit: 3.5, climb: 0 }",
        )
        .unwrap();
        assert_eq!(bake_space(def), Ok(space));
        let outside = json5::from_str(
            "{ landing: [0,-2147483648,0], radius: 12, flight_seconds: 3, orbit: 1, climb: 2 }",
        )
        .unwrap();
        assert!(bake_space(outside).unwrap_err().contains("space.landing"));
    }

    /// A planet's gravity is the engine's unless it says, within bounds, and
    /// goes with the planet the world is on.
    #[test]
    fn a_planet_has_its_own_gravity() {
        assert_eq!(fixture().gravity(), 1.0);
        // The fixture's home doesn't say, so it goes in beside another field.
        let with = |gravity: &str| {
            planet_with(
                "  player",
                &format!("\"fixture:human\",\n  gravity: {gravity}"),
            )
        };
        for gravity in ["0.05", "4.5", "-1"] {
            let content = load(&with(gravity));
            let errors = content.errors.join("\n");
            let error = format!("`gravity` must be from 0.1 to 4, not {gravity}");
            assert!(errors.contains(&error), "{errors}");
        }
        let mut content = load(&with("0.5"));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content.set_planet("test:mine").unwrap();
        assert_eq!(content.gravity(), 0.5);
        content.set_planet("fixture:home").unwrap();
        assert_eq!(content.gravity(), 1.0);
    }

    /// The planets in a planet's sky are the loaded mods' others: one no
    /// mod has, or the planet itself, is an error, and the planet doesn't
    /// load; the fixture's sky shows the test mods' others.
    #[test]
    fn a_planets_sky_shows_planets_that_are_there() {
        let shown: Vec<&str> = (fixture().planet().unwrap().sky.bodies.planets.iter())
            .map(|other| other.planet.as_str())
            .collect();
        assert_eq!(
            shown,
            [
                "fixture:masses",
                "fixture:rugged",
                "fixture:pools",
                "fixture:varied"
            ]
        );
        let line = |planet: &str| {
            format!(r##"[{{ planet: "{planet}", color: "#ffffff", size: 2, period: 1 }}]"##)
        };
        for (planet, error) in [
            (
                "fixture:nowhere",
                "`sky.planets` 1: `planet`: no planet `fixture:nowhere`",
            ),
            ("mine", "a planet isn't in its own sky"),
        ] {
            // The whole list, for one naming `planet`.
            let text = planet_with("    planets", "[]");
            let text = text.replace(
                "    planets: [],",
                &format!("    planets: {},", line(planet)),
            );
            let start = text.find("    planets: [{").unwrap();
            let rest = &text[start..];
            let end = start
                + rest
                    .find("\n    ],")
                    .map_or(rest.find('\n').unwrap(), |end| end + 7);
            let text = format!(
                "{}{}",
                &text[..start + rest.find('\n').unwrap()],
                &text[end..]
            );
            let content = load(&text);
            let errors = content.errors.join("\n");
            assert!(errors.contains(error), "{errors}");
            assert!(content.planets.iter().all(|p| p.id != "test:mine"));
        }
    }

    /// A `cells` placement choosing among no trees fails, and a planet
    /// with none loads, with no trees.
    #[test]
    fn cells_choose_a_tree_or_are_left_out() {
        let text = planet_with("    cell", "6");
        let start = text.find("      feature: [").unwrap();
        let end = start + text[start..].find("      ],").unwrap() + "      ],".len();
        let empty = format!("{}      feature: [],{}", &text[..start], &text[end..]);
        let content = load(&empty);
        assert!(
            content
                .errors
                .iter()
                .any(|e| e.ends_with("`feature` is empty: name a tree to grow")),
            "{:#?}",
            content.errors
        );
        // Only the tufts: no `cells` placement, so no trees.
        let start = text.find("    {\n      feature: [").unwrap();
        let none = format!("{}  ],\n}}\n", &text[..start]);
        let mut content = load(&none);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content.set_planet("test:mine").unwrap();
        assert!(content.planet().unwrap().trees.is_none());
    }

    /// A planet's music: its silences and tracks, the sounds baked; and
    /// what's wrong with it is reported by its field.
    #[test]
    fn music_is_baked_and_checked() {
        let content = load(&planet_with("    silence", "[5, 9]"));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let mine = content.planets.iter().find(|p| p.id == "test:mine");
        let music = mine.unwrap().music.as_ref().unwrap();
        assert_eq!(music.silence, (5.0, 9.0));
        assert_eq!(music.tracks.len(), 3);
        assert_eq!(
            Some(music.tracks[0].sound),
            content.sound("fixture:day_tune")
        );
        assert_eq!(music.tracks[2].when.sky_light, Some([0, 7]));
        for (field, value, error) in [
            (
                "      { sound",
                r#""fixture:day_tune", biomes: ["missing"] }"#,
                "`music.tracks[0].biomes[0]`: no biome `test:missing`",
            ),
            ("    silence", "[9, 5]", "`music.silence` must be seconds"),
            ("    silence", "[-1, 5]", "`music.silence` must be seconds"),
            (
                "      { sound",
                r#""nothing" }"#,
                "`music.tracks[0].sound`: no sound `test:nothing`",
            ),
            (
                "      { sound",
                r#""fixture:day_tune", when: { sky_light: [9, 2] } }"#,
                "`music.tracks[0].when.sky_light` must be from 0",
            ),
        ] {
            let content = load(&planet_with(field, value));
            let errors = format!("{:?}", content.errors);
            assert!(errors.contains(error), "{value}: {errors}");
        }
    }

    #[test]
    fn a_planet_naming_what_isnt_there_fails_naming_the_field() {
        for (field, value, error) in [
            (
                "    rock",
                r#"{ block: "nothing" }"#,
                "`ground.rock`: no block `test:nothing`",
            ),
            (
                "    rock",
                r#"{ block: "fixture:stone", properties: { colour: "red" } }"#,
                "`ground.rock`: block `fixture:stone` has no property `colour`",
            ),
            (
                "    fluid",
                r#"{ block: "fixture:stone" }"#,
                "`sea.fluid`: block `fixture:stone` isn't a fluid",
            ),
            (
                "      { time",
                r##"0.2, color: "blue", light: "#ffffff" }"##,
                "`sky.colors` 1: `color`: `blue` isn't a hex color",
            ),
            ("    day", "0", "`sky.day` of 0: it's 1 to 10000000 seconds"),
            ("    cell", "1", "`placement.cell` of 1: it's 2 to 64"),
            (
                "      { feature",
                r#""fixture:nothing" }"#,
                "`features` 2: `feature` 1: no feature `fixture:nothing`",
            ),
            (
                "      chance",
                "[[NaN, 0, 0]]",
                "`placement.forests.chance`: a knot's `x` of NaN: it's a number from -1048576 to 1048576",
            ),
            (
                "      chance",
                "[[0, Infinity, 0]]",
                "`placement.forests.chance`: a knot's `y` of inf: it's a number from -1048576 to 1048576",
            ),
            (
                "    rock_line",
                "2147483647",
                "`shape.rock_line` of 2147483647: it's -1048576 to 1048576",
            ),
            (
                "    level",
                "-5000000",
                "`sea.level` of -5000000: it's -1048576 to 1048576",
            ),
            (
                "    depth",
                "5000",
                "`ground.depth` of 5000: it's 0 to 1024",
            ),
            (
                "    { feature",
                r#""fixture:tuft", placement: { type: "surface", chance: 1.5 } }"#,
                "`features` 1: `placement.chance` of 1.5: it's 0 to 1",
            ),
            (
                "        { feature",
                r#""fixture:oak", form: 0.3 }"#,
                "unknown field `form`, expected one of `feature`, `from`, `to` at line 129 column 35",
            ),
            (
                "    { feature",
                r#""fixture:tuft", placement: { type: "cells", cell: 6, forests: { scale: 1, octaves: 1, chance: [] }, kinds: { scale: 1, octaves: 1, altitude: 1 } } }"#,
                "a `cells` placement chooses among features: give `feature` as a list of `{ feature, from, to }`",
            ),
            (
                "    calm",
                "{ radius: 200, edge: 0 }",
                "`shape.calm`: `radius` is 0 or more, and `edge` more than 0",
            ),
            (
                "    clearing",
                "{ radius: NaN, edge: 24 }",
                "`placement.clearing`: `radius` is 0 or more, and `edge` more than 0",
            ),
            (
                "    kinds",
                "{ scale: 300, octaves: 2, altitude: 0 }",
                "`placement.kinds.altitude` of 0: it's more than 0",
            ),
            (
                "    kinds",
                "{ scale: 300, octaves: 0, altitude: 80 }",
                "`placement.kinds.octaves` of 0: it's 1 to 8",
            ),
            (
                "      { feature",
                r#""fixture:oak", from: 0.5, to: 0.2 }"#,
                "`features` 2: `feature` 1: `from` 0.5 isn't below `to` 0.2",
            ),
            (
                "      { feature",
                r#""fixture:oak", from: NaN }"#,
                "`features` 2: `feature` 1: `from` isn't a number",
            ),
            (
                "    kinds",
                "{ scale: 0.5, octaves: 2, altitude: 80 }",
                "`placement.kinds.scale` of 0.5: it's 1 to 1048576",
            ),
            (
                "    hills",
                "{ scale: 0, octaves: 3, height: 36 }",
                "`shape.hills.scale` of 0: it's 1 to 1048576",
            ),
            (
                "      ruggedness",
                "[[0, 0, 0], [0, 1, 0]]",
                "`shape.erosion.ruggedness`: the knots go in order of x, each once",
            ),
        ] {
            let content = load(&planet_with(field, value));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{field}: {value}: {:#?}",
                content.errors
            );
            // The fixture's still stands.
            assert_eq!(content.planet().unwrap().id, "fixture:home");
        }
    }

    /// A `surface` placement with a list chooses by the trees beside it: it
    /// needs some, features to choose among, and each a block's.
    #[test]
    fn a_surface_placement_chooses_by_the_trees() {
        let load = |feature: &str| {
            let line = format!(
                "  features: [\n    {{ feature: {feature}, placement: {{ type: \"surface\", \
                 chance: 0.5 }} }},\n"
            );
            let planet = planet_with("    rock", r#"{ block: "fixture:stone" }"#).replacen(
                "  features: [\n",
                &line,
                1,
            );
            Content::from_mods(test_mods(&[
                ("planets/mine.json5", &planet),
                (
                    "features/rock.json5",
                    r#"{ type: "block", block: "fixture:stone" }"#,
                ),
                (
                    "features/cap.json5",
                    r#"{ type: "block", block: "fixture:mushroom" }"#,
                ),
            ]))
        };
        let content = load(r#"[{ feature: "fixture:tuft", to: 0 }, { feature: "fixture:fern" }]"#);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let planet = content.planets.iter().find(|p| p.id.starts_with("test:"));
        let cover = &planet.unwrap().covers[0];
        assert_eq!(cover.kinds.len(), 2);
        assert_eq!(cover.kinds[0].to, 0.0);
        assert_eq!(cover.kinds[1].blocks.end, cover.blocks.len());
        // They go only where all of them can stand: a mushroom on rock, but
        // not one that's beside a tuft in the list. What needs no support
        // goes on the top alone, and so does a list with it.
        let on = |feature: &str| {
            let content = load(feature);
            assert!(content.errors.is_empty(), "{:#?}", content.errors);
            let planet = content.planets.iter().find(|p| p.id.starts_with("test:"));
            let cover = &planet.unwrap().covers[0];
            let rock = cover.on.contains(&planet.unwrap().ground.rock);
            (cover.top_only, cover.on.len(), rock)
        };
        let (tuft, cap) = (r#"{ feature: "fixture:tuft" }"#, r#"{ feature: "cap" }"#);
        let rock = r#"{ feature: "rock" }"#;
        let tufts = on(&format!("[{tuft}]"));
        assert!(!tufts.0 && tufts.1 > 0 && !tufts.2, "{tufts:?}");
        let caps = on(&format!("[{cap}]"));
        assert!(!caps.0 && caps.2, "{caps:?}");
        assert_eq!(on(&format!("[{tuft}, {cap}]")), tufts);
        assert_eq!(on(&format!("[{cap}, {tuft}]")), tufts);
        assert_eq!(on(&format!("[{tuft}, {rock}]")), (true, 1, false));
        for (feature, error) in [
            (
                "[]",
                "`features` 1: `feature` is empty: name a feature to place",
            ),
            (
                r#"[{ feature: "fixture:oak" }]"#,
                "`feature` 1: `fixture:oak` isn't a `block` feature, which a `surface` placement places",
            ),
            (
                r#"[{ feature: "fixture:tuft", from: 1, to: 0 }]"#,
                "`feature` 1: `from` 1 isn't below `to` 0",
            ),
        ] {
            let errors = load(feature).errors;
            assert!(errors.iter().any(|e| e.ends_with(error)), "{errors:#?}");
        }
        // With no trees, there's nothing to choose by.
        let choices = FeatureChoiceDef::Choices(vec![GrowDef {
            feature: "tuft".into(),
            from: None,
            to: None,
        }]);
        let placed = PlacedFeatureDef {
            feature: choices,
            placement: PlacementDef::Surface(SurfaceDef {
                chance: 0.5,
                since_generator: 0,
            }),
        };
        let error = bake_features(&[placed], "fixture", fixture()).unwrap_err();
        assert!(error.contains("needs a `cells` placement"), "{error}");
    }

    /// A `structures` placement places its structure features, picked
    /// evenly; a feature that isn't a structure, a cell narrower than the
    /// widest structure, or picks by noise are errors.
    #[test]
    fn a_structures_placement_places_structure_features() {
        // The fixture's planet, a `structures` placement added to its own.
        let structures = |feature: &str, cell: u32| {
            planet_with("    rock", r#"{ block: "fixture:stone" }"#).replacen(
                "  features: [\n",
                &format!(
                    "  features: [\n    {{ feature: {feature}, placement: {{ type: \"structures\", \
                     cell: {cell}, chance: 0.5 }} }},\n"
                ),
                1,
            )
        };
        let mut content = load(&structures(r#""fixture:hut""#, 64));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content.set_planet("test:mine").unwrap();
        let placed = content.planet().unwrap().structures.as_ref().unwrap();
        assert_eq!((placed.cell, placed.per_thousand), (64, 500));
        assert_eq!(placed.place[0].0.id, "fixture:hut");
        for (bad, says) in [
            (
                structures(r#""fixture:oak""#, 64),
                "isn't a structure feature",
            ),
            (structures(r#""fixture:hut""#, 3), "the widest structure"),
            (
                structures(r#"[{ feature: "fixture:hut", to: 0.5 }]"#, 64),
                "evenly",
            ),
        ] {
            let errors = load(&bad).errors.join("\n");
            assert!(errors.contains(says), "{errors}");
        }
    }

    #[test]
    fn strata_change_the_host_and_keep_the_ore() {
        let content = fixture();
        let planet = content
            .planets
            .iter()
            .find(|p| p.id == "fixture:regions")
            .unwrap();
        let beds = planet.strata.as_ref().unwrap();
        let ore = |rock: &str| {
            content
                .block_state(
                    "fixture:stone",
                    &[("rock", rock), ("ore", "fixture:copper")],
                )
                .unwrap()
        };
        let copper = ore("fixture:stone");
        for (material, table) in &beds.materials {
            assert_eq!(table[copper.0 as usize], ore(&material.material));
            assert_eq!(table[planet.ground.top.0 as usize], planet.ground.top);
        }
    }

    /// The test mods' `varied` planet lists its biomes, each filled in
    /// from the planet's ground, placed by the climate it names.
    #[test]
    fn the_varied_planet_has_its_biomes() {
        let content = fixture();
        let planet = (content.planets.iter())
            .find(|p| p.id == "fixture:varied")
            .unwrap();
        let biomes = planet.biomes.as_ref().unwrap();
        let ids: Vec<&str> = biomes.list.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "fixture:grassland",
                "fixture:desert",
                "fixture:highlands",
                "fixture:wetlands"
            ]
        );
        // `damp` sorts before `warmth`, after the land's four.
        let names: Vec<&str> = biomes.climate.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["damp", "warmth"]);
        assert_eq!(biomes.blend, 0.4);
        let [grassland, desert, highlands, _] = &biomes.list[..] else {
            unreachable!()
        };
        assert_eq!(grassland.ground, planet.ground);
        assert_eq!(grassland.land, BiomeLand::PLANET);
        let sand = block_with("soil", &[("soil", "fixture:sand")]);
        assert_eq!((desert.ground.top, desert.ground.depth), (sand, 6));
        assert_eq!(desert.ground.rock, planet.ground.rock);
        assert_eq!(desert.ground.shore, planet.ground.shore);
        assert_eq!(desert.land.rugged, 0.0);
        assert_eq!(desert.ranges, [(4, -1.0, 0.0), (5, 0.3, 1.0)]);
        assert_eq!(highlands.ranges, [(0, 0.0, 1.0), (5, -1.0, -0.3)]);
        // The home planet has none.
        assert!(content.planet().unwrap().biomes.is_none());
    }

    /// The test mods' planet with `biomes` added, and `files` in the test
    /// mod.
    fn load_biomes(biomes: &str, files: &[(&str, &str)]) -> Content {
        let text = planet_with("    rock", r#"{ block: "fixture:stone" }"#);
        let end = text.rfind('}').unwrap();
        let text = format!("{}  biomes: {biomes},\n}}\n", &text[..end]);
        let mut files = files.to_vec();
        files.push(("planets/mine.json5", &text));
        Content::from_mods(test_mods(&files))
    }

    #[test]
    fn a_bad_biome_fails_naming_what_is_wrong() {
        let planet =
            r#"{ climate: { warmth: { scale: 300, octaves: 2 } }, blend: 0.2, list: ["test:b"] }"#;
        for (biome, planets, error) in [
            (
                "{ climate: { warmth: [0.5, 0.2] } }",
                planet,
                "`climate.warmth` of [0.5, 0.2]: two numbers from -1 to 1",
            ),
            (
                "{ climate: { warmth: [-2, 0] } }",
                planet,
                "`climate.warmth` of [-2, 0]: two numbers from -1 to 1",
            ),
            (
                "{ land: { hills: -1 } }",
                planet,
                "`land.hills` of -1: it's 0 to 16",
            ),
            (
                "{ ground: { top: { block: \"fixture:nothing\" } } }",
                planet,
                "`ground.top`: ",
            ),
            (
                "{ climate: { damp: [0, 1] } }",
                planet,
                "`biomes`: `list` 1: biome `test:b` is placed in `damp`, which isn't in the \
                 planet's climate",
            ),
            (
                "{}",
                r#"{ blend: 0.2, list: ["test:nothing"] }"#,
                "`biomes`: `list` 1: no biome `test:nothing`",
            ),
            (
                "{}",
                r#"{ blend: 0, list: ["test:b"] }"#,
                "`biomes`: `blend` of 0: it's more than 0, at most 4",
            ),
            (
                "{}",
                r#"{ blend: 0.2, list: [] }"#,
                "`biomes`: `list`: 1 to 255 biomes",
            ),
            (
                "{}",
                r#"{ climate: { inland: { scale: 300, octaves: 2 } }, blend: 0.2, list: ["test:b"] }"#,
                "`biomes`: `climate.inland`: `inland` is the land's own",
            ),
        ] {
            let content = load_biomes(planets, &[("biomes/b.json5", biome)]);
            assert!(
                content.errors.iter().any(|e| e.contains(error)),
                "{biome} {planets}: {:#?}",
                content.errors
            );
        }
        // A biome's cover stands on its own ground, and a planet's (the
        // tufts) on any of its biomes', not on the planet's own grass, which
        // no land is where every biome's is stone.
        let stone =
            r#"ground: { top: { block: "fixture:stone" }, shore: { block: "fixture:stone" } }"#;
        let bush =
            r#"{ feature: "fixture:dead_bush", placement: { type: "surface", chance: 0.5 } }"#;
        let bare = format!("{{ {stone} }}");
        let bushy = format!("{{ {stone}, features: [{bush}] }}");
        let cant = "can't stand on any of the ground, by its `support`";
        for (list, biome, error) in [
            (
                r#"["test:c", "test:b"]"#,
                &bushy,
                format!("`biomes`: `list` 2: its `features`: `fixture:dead_bush` {cant}"),
            ),
            (
                r#"["test:b"]"#,
                &bare,
                format!("json5: `features`: `fixture:tuft` {cant}"),
            ),
        ] {
            let content = load_biomes(
                &format!("{{ blend: 0.2, list: {list} }}"),
                &[("biomes/b.json5", biome), ("biomes/c.json5", "{}")],
            );
            assert!(
                content.errors.iter().any(|e| e.contains(&error)),
                "{error}: {:#?}",
                content.errors
            );
        }
        // And one that's fine, using the land's own climate.
        let content = load_biomes(
            planet,
            &[("biomes/b.json5", "{ climate: { inland: [0, 1] } }")],
        );
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
    }

    #[test]
    fn bad_rivers_and_plateaus_fail_naming_what_is_wrong() {
        let rivers = |r: &str| planet_with("    rock_line", &format!("100,\n    rivers: {r}"));
        let plateaus = |p: &str| planet_with("    rock_line", &format!("100,\n    plateaus: {p}"));
        let river = "scale: 600, octaves: 3, bed: 8";
        let plateau = "scale: 400, octaves: 2, height: 30";
        for (text, error) in [
            (
                rivers(&format!("{{ {river}, width: 0, banks: 0.1, reach: 20 }}")),
                "`shape.rivers.width` of 0: it's more than 0, at most 1",
            ),
            (
                rivers(&format!("{{ {river}, width: 0.1, banks: 2, reach: 20 }}")),
                "`shape.rivers.banks` of 2: it's more than 0, at most 1",
            ),
            (
                rivers(&format!("{{ {river}, width: 0.1, banks: 0.1, reach: 0 }}")),
                "`shape.rivers.reach` of 0: it's more than 0",
            ),
            (
                plateaus(&format!("{{ {plateau}, threshold: 2, edge: 0.1 }}")),
                "`shape.plateaus.threshold` of 2: it's -1 to 1",
            ),
            (
                plateaus(&format!("{{ {plateau}, threshold: 0.5, edge: 0 }}")),
                "`shape.plateaus.edge` of 0: it's more than 0, at most 1",
            ),
            (
                plateaus("{ scale: 400, octaves: 2, height: 0, threshold: 0.5, edge: 0.1 }"),
                "`shape.plateaus.height` of 0: it's more than 0",
            ),
        ] {
            let content = load(&text);
            assert!(
                content.errors.iter().any(|e| e.contains(error)),
                "{text}: {:#?}",
                content.errors
            );
        }
        let content = load(&rivers(&format!(
            "{{ {river}, width: 0.1, banks: 0.1, reach: 20 }}"
        )));
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
    }

    /// A biome's features are baked as a planet's are, each placed only
    /// in its biome.
    #[test]
    fn biomes_place_their_own_features() {
        let content = fixture();
        let varied = (content.planets.iter())
            .find(|p| p.id == "fixture:varied")
            .unwrap();
        assert!(varied.covers.is_empty() && varied.trees.is_none());
        let list = &varied.biomes.as_ref().unwrap().list;
        let desert = &list[1].features;
        assert_eq!(desert.covers[0].blocks, [block("dead_bush")]);
        assert_eq!(desert.covers[0].biome, Some(1));
        assert!(desert.trees.is_none());
        assert_eq!(desert.veins[0].biome, Some(1));
        let wetlands = list[3].features.trees.as_ref().unwrap();
        assert_eq!(wetlands.biome, Some(3));
        assert_eq!(wetlands.grow.len(), 1);
        assert_eq!(desert.pools[0].biome, Some(1));
        assert_eq!(desert.rocks[0].biome, Some(1));
        assert_eq!(desert.structures.as_ref().unwrap().biome, Some(1));
    }
}
