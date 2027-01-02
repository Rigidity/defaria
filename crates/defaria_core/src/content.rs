//! Game content from mods: materials, textures, models, blocks and items,
//! declared in JSON5 files. The format is documented in `docs/modding.md`.
//!
//! Every mod is a folder in `assets/mods/` with a `mod.json5` manifest and
//! a folder per kind of definition. The base game is the `defaria` mod. A
//! definition's id is its mod's id and the filename without its extension, so
//! `blocks/ores/iron.json5` in mod `defaria` is block `defaria:iron`.
//! References inside a file may leave out the mod (`stone` means
//! `<this mod>:stone`).
//!
//! Loading reads every mod once, at startup ([`Content`]'s `FromWorld`),
//! in three steps:
//!
//! 1. [`load`] reads the folders and orders the mods by dependency.
//! 2. [`bake`] parses each file and resolves the references between them,
//!    working out up front everything the game needs per frame: each block
//!    state's faces, already rotated and with their texture's layer in the
//!    block texture array.
//! 3. The result is the [`Content`] resource. Chunks store [`BlockState`]s,
//!    which index [`Content::states`].
//!
//! A broken file is reported (logged, and kept in [`Content::errors`]) and
//! left out, along with anything that refers to it; everything else still
//! loads. The layer images themselves load through the asset server (see
//! `voxel_material`), so they hot reload, as scripts do. The rest hot
//! reloads too, in the windowed game's dev builds: [`watch`] notices a mod's files
//! change, and `defaria::mod_reload` loads the content again and plays on
//! with it.

mod bake;
pub use bake::{shaped_id, shaped_parts, title_case, with_article};
mod combine;
mod connect;
mod drops;
mod feature;
pub mod hazard;
mod heat;
pub mod item_parts;
mod kind;
pub use kind::{DefKind, manifest_schema};
mod climate;
pub mod clue;
mod kit;
pub mod load;
mod machine;
pub mod matcher;
mod next;
pub mod palette;
mod particles;
mod place;
mod planet;
mod player;
pub mod quest;
mod reaction;
mod recipe;
pub mod schema;
mod ship;
mod sky;
pub(crate) mod sound;
pub(crate) mod stat;
mod state_name;
pub mod structure;
mod support;
mod system;
mod theme;
pub mod watch;
mod wear;

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::PathBuf,
    sync::Arc,
};

use bevy::{
    asset::io::file::FileAssetReader, math::DVec3, platform::collections::HashMap, prelude::*,
};

pub use bake::MAX_TILES;
pub use climate::{
    Calendar, Climate, Hollows, MAX_STREAKS, Precipitation, Puddles, RainLook, Season, overcast,
};
pub use clue::Clue;
pub use combine::{COMBINED, PART_SEPARATOR, split_axis};
pub use connect::{CORNERS, Connections, Corners, Joins, Rule, SIDE_VALUES};
pub use drops::{BlockDrop, ItemOutput};
pub use feature::{
    Crown, Feature, Limbs, MAX_POOL_SIZE, MAX_ROCK_HEIGHT, MAX_ROCK_SIZE, MAX_TREE_REACH,
    MAX_TRUNK, POOL_REACH, Pool, ROCK_REACH, Rock, ShapedPart, ShapedTree, StructureFeature, Top,
    Tree, TreeForm, TreeShape, Trunk, VEIN_REACH, Vein, apart,
};
pub use heat::{HeatLook, MAX_SHAKE};
pub use kit::Kit;
pub use machine::{
    Burns, Drill, Emits, EnergySpec, FluidMover, Gauge, ItemFilter, MAX_PUMP_REACH, MAX_SLOT_SIZE,
    MAX_SLOTS, Machine, MachinePort, MachineRecipes, Pump, SlotGroupSpec, TankSpec, resolve_face,
};
#[cfg(any(test, feature = "test-support"))]
pub use next::vines;
pub use next::{Around, NextPart, NextRule, Target};
use palette::Palette;
pub use particles::{BlockParticles, GivesOff, ParticleEffect, Puffs};
pub use place::Placement;
pub use planet::{
    Biome, BiomeLand, Biomes, CaveCover, Caverns, Caves, Cliffs, Cover, CoverKind, Features,
    Galleries, Ground, Grow, Knot, LAND_CLIMATE, Land, MAX_CLIMATE, MAX_HEIGHT, Masses, Music,
    Noise, Noise3, Overhangs, Planet, PlanetBiome, Plateaus, Pools, Regions, Ring, Rivers, Rocks,
    Sea, Shape, Space, Strata, Structures, Track, Trees, Veins,
};
pub use player::{
    FallRules, HAND_ROOM, HandBox, HandLook, JumpRules, Launch, PickupRules, PlayerRules, WearSlot,
};
pub use quest::{Goal, GoalKind, Quest, Reach};
pub use reaction::Reaction;
pub use recipe::{HAND, Recipe, RecipeInput, RecipeOutput, Repair, share};
pub use schema::GameSound;
pub use schema::{Direction, Irrigation, ItemAction, ModSide, PlaceFrom, PortRole, Render, Solver};
pub use ship::{LaunchPad, MAX_SHIP_SIZE, ShipPart, Thruster};
pub use sky::{
    MAX_DAY, MAX_MOONS, MAX_SKY_PLANETS, MAX_STARS, Moon, Sky, SkyBodies, SkyBody, SkyColors,
    SkyPlanet, Stars,
};
pub use sound::{BlockSound, BlockSounds, ItemSounds, MAX_PITCH, Sound};
pub use stat::{Activity, AtLimit, Food, Heals, StatKind, StatWarns};
pub use state_name::StateName;
pub use structure::Structure;
pub use support::{Support, SupportBy, SupportSide};
pub use system::{MAX_ORBITS, Orbit, StarSystem};
pub use theme::{MAX_WAYPOINT_COLORS, Theme};
pub use wear::Wear;

/// The mods folder, relative to `assets/`.
pub const MODS_DIR: &str = "mods";
/// The test mods' folder, relative to `assets/`: what the engine's tests
/// and scenarios play with instead of the base game (see "Tests and the
/// test mods" in `docs/modding.md`).
pub const TEST_MODS_DIR: &str = "test-mods";
/// The trial mods' folder, relative to `assets/`: the base game (a link to
/// it) with content the designer is trying out on top (see "Trial mods" in
/// `docs/modding.md`).
pub const TRIAL_MODS_DIR: &str = "trial-mods";
/// The id of the block that's nothing at all. Not defined by any mod.
pub const AIR: &str = "air";
/// The brightest light level, in each colour channel and the sky's.
pub const MAX_LIGHT: u8 = 15;
/// [`State::occludes`] bits for every side.
const ALL_SIDES: u8 = (1 << Direction::ALL.len()) - 1;

pub struct ContentPlugin;

impl Plugin for ContentPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Content>();
    }
}

/// A block in one particular state: an index into [`Content::states`].
/// State 0 is always air.
#[derive(
    Reflect,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct BlockState(pub u16);

impl BlockState {
    pub const AIR: Self = Self(0);

    pub fn is_air(self) -> bool {
        self == Self::AIR
    }
}

impl Direction {
    pub const ALL: [Direction; 6] = [
        Direction::Up,
        Direction::Down,
        Direction::North,
        Direction::South,
        Direction::East,
        Direction::West,
    ];

    /// The unit vector pointing out of this side of a block.
    pub fn normal(self) -> IVec3 {
        match self {
            Direction::Up => IVec3::Y,
            Direction::Down => IVec3::NEG_Y,
            Direction::North => IVec3::NEG_Z,
            Direction::South => IVec3::Z,
            Direction::East => IVec3::X,
            Direction::West => IVec3::NEG_X,
        }
    }

    pub fn from_normal(normal: IVec3) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.normal() == normal)
    }

    pub fn opposite(self) -> Self {
        match self {
            Direction::Up => Direction::Down,
            Direction::Down => Direction::Up,
            Direction::North => Direction::South,
            Direction::South => Direction::North,
            Direction::East => Direction::West,
            Direction::West => Direction::East,
        }
    }

    /// This side's bit in a set of sides kept as a `u8`.
    pub fn bit(self) -> u8 {
        1 << self as u8
    }

    /// The direction nearest `dir`: the one along its largest component.
    /// Ties go to Y, then X.
    pub fn along(dir: Vec3) -> Self {
        let a = dir.abs();
        if a.y >= a.x && a.y >= a.z {
            if dir.y < 0.0 {
                Direction::Down
            } else {
                Direction::Up
            }
        } else if a.x >= a.z {
            if dir.x < 0.0 {
                Direction::West
            } else {
                Direction::East
            }
        } else if dir.z < 0.0 {
            Direction::North
        } else {
            Direction::South
        }
    }

    /// The name of the axis the direction runs along.
    pub fn axis_name(self) -> &'static str {
        match self {
            Direction::Up | Direction::Down => "y",
            Direction::East | Direction::West => "x",
            Direction::North | Direction::South => "z",
        }
    }

    /// The side named `name` (as [`Direction::name`] writes it), if any.
    pub fn from_name(name: &str) -> Option<Direction> {
        Direction::ALL.into_iter().find(|side| side.name() == name)
    }

    /// The name it's written with in mod files.
    pub fn name(self) -> &'static str {
        match self {
            Direction::Up => "up",
            Direction::Down => "down",
            Direction::North => "north",
            Direction::South => "south",
            Direction::East => "east",
            Direction::West => "west",
        }
    }
}

/// A loaded mod's manifest.
#[derive(Debug, Clone)]
pub struct ModInfo {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub authors: Vec<String>,
    /// The mod folder's asset path, such as `mods/defaria`, or where a
    /// mod a server sent says it's from (`received/<id>`).
    pub dir: String,
    pub side: ModSide,
}

/// A tile: grayscale images colored by palettes and stacked, bottom first.
#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    /// The texture file's id, with the materials for its inputs if it has
    /// any: `defaria:log_side(wood=defaria:hushwood)`.
    pub id: String,
    /// The texture file's id alone: `defaria:log_side`.
    pub template: String,
    pub layers: Vec<TextureLayer>,
    /// Whether a cut-out block's face shows it, so its mipmaps keep its
    /// share of solid pixels (see `block_texture`).
    pub cutout: bool,
    pub foliage: f32,
    /// How it moves. Its images' frames (see `block_texture`) only show
    /// with one.
    pub animation: Option<Animation>,
    /// Whether faces showing it join their neighbours, and the pieces they
    /// join with.
    pub connect: Option<Connect>,
}

/// How a connected [`Texture`]'s faces join their neighbours: each
/// quarter of a face shows the quarter of one of five pieces, by whether
/// it joins the neighbours beside it (see [`Piece`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Connect {
    pub pieces: ConnectPieces,
    /// Block states its faces join besides those showing the same
    /// texture on that side, sorted.
    pub with: Vec<BlockState>,
}

impl Connect {
    /// Whether a face joins `block` beyond its `with`.
    pub fn with(&self, block: BlockState) -> bool {
        self.with.binary_search(&block).is_ok()
    }
}

/// Where a connected texture's four other pieces come from.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectPieces {
    /// Layers whose images are strips of the four, in [`Piece`] order
    /// from [`Piece::Horizontal`], or single images the same in each.
    Layers(Vec<TextureLayer>),
    /// Made from the texture: its frame this many pixels wide is covered
    /// by the pixels inside it where the face joins.
    Border(u32),
}

/// The pieces a quarter of a connected face can show, by which of its
/// neighbours it joins: the one beside it across its vertical edge
/// (left or right), across its horizontal edge (above or below), and
/// across its corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Piece {
    /// Joins neither edge's neighbour: the texture's own look.
    Outer = 0,
    /// Joins the neighbour to its left or right only.
    Horizontal = 1,
    /// Joins the neighbour above or below only.
    Vertical = 2,
    /// Joins both, but not the one across the corner.
    Inner = 3,
    /// Joins all three.
    Middle = 4,
}

impl Piece {
    /// Every piece, in order: each at its own number.
    pub const ALL: [Piece; 5] = [
        Piece::Outer,
        Piece::Horizontal,
        Piece::Vertical,
        Piece::Inner,
        Piece::Middle,
    ];

    /// The widest a [`ConnectPieces::Border`] can be: under half a tile.
    pub const MAX_BORDER: u32 = 7;

    /// The piece a quarter shows, by whether it joins the neighbour across
    /// its vertical edge, its horizontal edge and its corner.
    pub fn of(across: bool, above: bool, corner: bool) -> Self {
        match (across, above) {
            (false, false) => Piece::Outer,
            (true, false) => Piece::Horizontal,
            (false, true) => Piece::Vertical,
            (true, true) if corner => Piece::Middle,
            (true, true) => Piece::Inner,
        }
    }
}

/// How a [`Texture`] moves: it steps through the frames its images hold,
/// and scrolls along flowing fluid faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animation {
    /// Seconds each frame shows for, more than 0: `None` for a texture
    /// that only scrolls.
    pub frame_time: Option<f32>,
    /// Whether each frame fades into the next.
    pub blend: bool,
    /// Blocks a second it scrolls along a flowing fluid's faces, 0 or more.
    pub scroll: f32,
    /// Optional pulsing glow in the top rows of the texture.
    pub flicker: Option<schema::FlickerDef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextureLayer {
    /// The image's asset path, relative to `assets/`.
    pub image: String,
    pub palette: Palette,
}

/// Mesh data with named texture slots. Blocks use models now; entities
/// can later.
#[derive(Debug, Clone)]
pub struct Model {
    pub id: String,
    /// Each slot and the slot it falls back to.
    pub slots: BTreeMap<String, Option<String>>,
    pub occludes: Vec<Direction>,
    /// What things bump into, in the block's own coordinates.
    pub collision: Vec<BlockBox>,
    /// What the crosshair picks: its `target`, or else its collision.
    pub target: Vec<BlockBox>,
    pub faces: Vec<ModelFace>,
    /// For a model made of boxes, the boxes its faces were made from,
    /// which are made again when it turns (see `bake::model::turned`).
    pub boxes: Option<Vec<BlockBox>>,
}

/// A box inside a block, in the block's own coordinates: a full block runs
/// from `(0, 0, 0)` to `(1, 1, 1)`. Always within that, and never empty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockBox {
    pub min: Vec3,
    pub max: Vec3,
}

impl BlockBox {
    pub const FULL: Self = Self {
        min: Vec3::ZERO,
        max: Vec3::ONE,
    };
}

#[derive(Debug, Clone)]
pub struct ModelFace {
    pub slot: String,
    pub cull: Option<Direction>,
    /// Worked out from the first three vertices.
    pub normal: Vec3,
    /// Three or four, counter-clockwise seen from the front.
    pub vertices: Vec<Vertex>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub pos: Vec3,
    /// Within the face's tile, `v` pointing down the image.
    pub uv: Vec2,
}

/// A material: what a texture layer is colored with, and a value that
/// properties can take, such as a log's wood.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub id: String,
    /// Available to item descriptions through a material property.
    pub description: Option<String>,
    /// Shown in names that use it, such as "Birch Log".
    pub name: String,
    pub tags: Vec<String>,
    pub palette: Palette,
    /// Palettes for particular uses, by role.
    pub palettes: BTreeMap<String, Palette>,
    /// How hard it is to break; see [`State::hardness`].
    pub hardness: f32,
    /// What a whole block of it weighs, on the game's weight scale (stone
    /// 2; see "Weight" in `docs/modding.md`).
    pub weight: f32,
    /// Its other named numbers, such as `conductivity`. Not `hardness` or
    /// `weight`, which [`Material::stat`] reads from their fields.
    pub stats: BTreeMap<String, f32>,
    /// What blocks of it sound like.
    pub sounds: BlockSounds,
    /// The particles that come off blocks of it.
    pub particles: BlockParticles,
    /// The tool blocks made of it need, if any.
    pub tool: Option<BlockTool>,
}

/// The stats every material has, read from fields rather than `stats`.
pub const BUILT_IN_STATS: [&str; 2] = ["hardness", "weight"];

/// The stat called `name` of a material, block state or item state: one
/// of the [`BUILT_IN_STATS`] from its field, or one of its `stats`.
fn stat_of(name: &str, hardness: f32, weight: f32, stats: &BTreeMap<String, f32>) -> Option<f32> {
    match name {
        "hardness" => Some(hardness),
        "weight" => Some(weight),
        _ => stats.get(name).copied(),
    }
}

impl Material {
    /// The stat called `name`: `hardness`, `weight` or one of its `stats`.
    pub fn stat(&self, name: &str) -> Option<f32> {
        stat_of(name, self.hardness, self.weight, &self.stats)
    }

    /// The palette for `role`, or the main one.
    pub fn palette_for(&self, role: Option<&str>) -> Palette {
        role.and_then(|role| self.palettes.get(role))
            .copied()
            .unwrap_or(self.palette)
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// The value of an optional material property that has no material.
pub const NONE: &str = "none";

/// A block or item property: its values, the default first.
#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    pub name: String,
    /// Plain values, material ids (and maybe [`NONE`]) for a material
    /// property, or the ids of fluids' blocks.
    pub values: Vec<String>,
    /// Whether the values are materials.
    pub materials: bool,
    /// Whether the values are fluids. Only for block properties.
    pub fluids: bool,
    /// Whether the block's item carries it, so each value is a different
    /// item. Only for block properties.
    pub item: bool,
    /// How a placed block picks the value. Only for block properties.
    pub place: Option<Placement>,
    /// What it's called in tooltips, if not its name in title case.
    pub label: Option<String>,
}

/// What a chunk loader block keeps loaded around its chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadsChunks {
    pub reach: crate::streaming::Reach,
    /// Only while its machine is working; otherwise its own chunk alone.
    pub while_active: bool,
}

impl Property {
    /// `value` as this property has it, written in `namespace`'s files: a
    /// material's or a fluid's id there can leave out its mod.
    pub fn qualified(&self, value: &str, namespace: &str) -> Result<String, String> {
        if (self.materials || self.fluids) && value != NONE {
            qualify(value, namespace)
        } else {
            Ok(value.into())
        }
    }

    /// What it's called in tooltips: its `name`, or its name in title
    /// case (`head` is "Head").
    pub fn display_name(&self) -> String {
        self.label.clone().unwrap_or_else(|| title_case(&self.name))
    }

    /// What its value `value` is called in tooltips: a material's name,
    /// or a plain value in title case. `None` for no material.
    pub fn display_value(&self, value: &str, content: &Content) -> Option<String> {
        if !self.materials {
            Some(title_case(value))
        } else if value == NONE {
            None
        } else {
            Some(content.materials.get(value)?.name.clone())
        }
    }
}

/// The index of the state with these property values, the rest at their
/// defaults, counting the last property fastest. `None` for a property or
/// value that isn't there.
fn state_offset(properties: &[Property], values: &[(&str, &str)]) -> Option<usize> {
    let mut index = vec![0; properties.len()];
    for &(name, value) in values {
        let p = properties.iter().position(|prop| prop.name == name)?;
        index[p] = properties[p].values.iter().position(|v| v == value)?;
    }
    Some(offset_of(properties, &index))
}

/// The offset of the state with these value indices: the last property
/// counts fastest.
fn offset_of(properties: &[Property], index: &[usize]) -> usize {
    let mut offset = 0;
    for (property, &i) in properties.iter().zip(index) {
        offset = offset * property.values.len() + i;
    }
    offset
}

/// The value indices of the state at `offset`; undoes [`offset_of`].
fn index_of(properties: &[Property], offset: usize) -> Vec<usize> {
    let mut rest = offset;
    let mut index = vec![0; properties.len()];
    for (p, property) in properties.iter().enumerate().rev() {
        index[p] = rest % property.values.len();
        rest /= property.values.len();
    }
    index
}

/// How many states the properties make.
fn state_count(properties: &[Property]) -> usize {
    properties
        .iter()
        .fold(1usize, |count, p| count.saturating_mul(p.values.len()))
}

/// A block and the range of [`BlockState`]s it owns.
#[derive(Debug, Clone)]
pub struct Block {
    pub id: String,
    /// Sorted by name.
    pub properties: Vec<Property>,
    pub first_state: u16,
    pub state_count: u16,
    /// The properties the engine sets from the neighbours, if it has them.
    pub connections: Option<Connections>,
    /// Its `corners` property, which the engine sets from the stairs
    /// around it, if it has one.
    pub corners: Option<Corners>,
    /// Its voxels' block entity, if they have one.
    pub block_entity: Option<schema::BlockEntityDef>,
    /// What it keeps loaded around its chunk, if it's a chunk loader.
    pub loads_chunks: Option<LoadsChunks>,
    /// Whether it's a gravestone (see [`Content::grave`]).
    pub grave: bool,
    /// Whether it's an item lying where a player put it down (see
    /// [`Content::lays`]).
    pub laid_item: bool,
    /// Whether players can mine it.
    pub mineable: bool,
    /// How much of a fall's damage landing on it does.
    pub fall_damage: f32,
    /// Whether it leaves its drops lying when it loses its support.
    pub drops_unsupported: bool,
    /// Whether using it sets the player's respawn point.
    pub respawn: bool,
    /// The ships built on it, if it's a launch pad.
    pub launch_pad: Option<LaunchPad>,
    /// Whether using it shows the ship on the launch pad beside it.
    pub launch_control: bool,
    /// What it does to a survival player in it or touching it.
    pub contact: Option<hazard::Contact>,
    /// The id of the script whose hooks run for it.
    pub script: Option<String>,
    /// What it must rest on, and on which side, if it needs support (see
    /// [`Content::supports`]).
    pub support: Option<Support>,
    /// The rules of its parts drawn by their neighbours (those with a
    /// `next`), in part order (see [`NextPart::rule`]).
    pub next: Vec<NextRule>,
    /// Groups it's in, which [matchers](matcher) pick blocks by.
    pub tags: Vec<String>,
}

/// The tool a block needs: only one of its kind and at least its level
/// does it any damage.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockTool {
    pub kind: String,
    pub level: f32,
}

/// What an item is as a tool, whatever its state; the rest are its states'
/// stats such as [`TOOL_DAMAGE`] and [`TOOL_INTERVAL`]. See
/// [`Content::tool`].
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub kinds: Vec<String>,
    /// What each hit that does damage wears it by.
    pub wear: f32,
    /// Whether it's held to a block rather than swung.
    pub steady: bool,
    /// If it heats up, how it works hot; how fast it does is its states'
    /// stats [`TOOL_HEATING`] and [`TOOL_COOLING`].
    pub heat: Option<ToolHeating>,
}

/// How a tool that heats up works hot, and how it looks.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolHeating {
    pub hot: f32,
    pub speed: f32,
    pub vent: f32,
    pub look: HeatLook,
}

/// An item's state as a tool that heats up (see `tool_heat`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeatStats {
    /// How much it heats each second it works, and cools each it doesn't.
    pub heating: f32,
    pub cooling: f32,
    /// The heat it hits `speed` times as often from.
    pub hot: f32,
    pub speed: f32,
    /// Seconds it vents for once it overheats.
    pub vent: f32,
}

/// An item's state as a tool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolStats<'a> {
    pub kinds: &'a [String],
    /// How much hardness a hit takes off what needs it.
    pub damage: f32,
    /// Seconds between its hits: a bare hand's, if it doesn't say.
    pub interval: f32,
    pub level: f32,
    /// How much wear it takes before it breaks, in
    /// [`WEAR_PER_USE`](crate::durability::WEAR_PER_USE)ths of a use;
    /// `None` if it never wears (see `durability`).
    pub durability: Option<u32>,
    /// What each hit that does damage wears it by, in the same.
    pub wear: u32,
    /// Whether it's held to a block rather than swung: the hand shakes, and
    /// a hit that does less than `damage` wears it that much less.
    pub steady: bool,
    /// Set if it heats up as it works.
    pub heat: Option<HeatStats>,
}

impl ToolStats<'_> {
    /// Whether it's one of the kind and level `needs` asks for.
    pub fn works(&self, needs: &BlockTool) -> bool {
        self.is(&needs.kind) && self.level >= needs.level
    }

    /// Whether it's a tool of this kind.
    pub fn is(&self, kind: &str) -> bool {
        self.kinds.iter().any(|own| own == kind)
    }
}

/// The item stats a tool's `damage`, `interval`, `level` and `durability` are kept as.
pub const TOOL_DAMAGE: &str = "tool_damage";
pub const TOOL_INTERVAL: &str = "tool_interval";
pub const TOOL_LEVEL: &str = "tool_level";
pub const TOOL_DURABILITY: &str = "tool_durability";
/// And its `heat`'s `heating` and `cooling`.
pub const TOOL_HEATING: &str = "tool_heating";
pub const TOOL_COOLING: &str = "tool_cooling";

impl Block {
    /// Whether each voxel of the block has a block entity: if it asks
    /// for one, or it's a machine or a conduit (which keeps what it
    /// carries and its blocked faces there), which get one when baked.
    pub fn has_block_entity(&self) -> bool {
        self.block_entity.is_some()
    }

    /// Whether it's a conduit: it connects by its `conduit`.
    pub fn is_conduit(&self) -> bool {
        self.connections
            .as_ref()
            .is_some_and(|connections| matches!(connections.rule, Rule::Conduit))
    }

    /// Every property at its first value.
    pub fn default_state(&self) -> BlockState {
        BlockState(self.first_state)
    }

    /// The state with the given property values, the rest at their
    /// defaults. `None` for a property or value the block doesn't have.
    pub fn state(&self, values: &[(&str, &str)]) -> Option<BlockState> {
        let offset = state_offset(&self.properties, values)?;
        Some(BlockState(self.first_state + offset as u16))
    }

    /// Every state it has.
    pub fn states(&self) -> impl Iterator<Item = BlockState> + use<> {
        (self.first_state..self.first_state + self.state_count).map(BlockState)
    }
}

/// What a block state looks like, ready to mesh.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// Index into [`Content::blocks`].
    pub block: usize,
    /// What it's called, with its property values filled in.
    pub name: String,
    /// The properties its name fills in (`{wood} Log`: `wood`), which its
    /// item's tooltip doesn't list again.
    pub named: Vec<String>,
    /// Property name and value, in the block's property order.
    pub values: Vec<(String, String)>,
    /// Every part's faces, in part order, but those of parts drawn by
    /// their neighbours.
    pub faces: Vec<BakedFace>,
    /// The faces of its parts drawn by their neighbours (those with a
    /// `next`), in part order: see [`Content::next_faces`].
    pub next_faces: Vec<BakedFace>,
    /// Those parts, each with its faces in `next_faces` and its boxes in
    /// `next_collision` and `next_target`.
    pub next_parts: Vec<NextPart>,
    /// The collision boxes of its parts drawn by their neighbours, in part
    /// order: see [`Content::collision`].
    pub next_collision: Vec<BlockBox>,
    /// Their target boxes, in part order: see [`Content::target`].
    pub next_target: Vec<BlockBox>,
    /// The side each of `next_target` reaches, as `target_reaches`.
    pub next_target_reaches: Vec<Option<Direction>>,
    /// The boxes things bump into and the crosshair picks, rotated with the
    /// model: every part's, in part order. Empty for air and anything you
    /// walk through.
    pub collision: Vec<BlockBox>,
    /// The boxes the crosshair picks, rotated with the model: every
    /// part's `target`, or its collision boxes if it gives none, or the
    /// whole block if that leaves none (and no part drawn by its
    /// neighbours has any). Empty for air, fluids and blocks with
    /// `surface_detail: true`. See [`Content::target`] for those with the parts
    /// drawn by the neighbours.
    pub target: Vec<BlockBox>,
    /// For each of `target`, the side its part reaches out to, if it
    /// reaches one (a conduit's arm): the side the wrench works on when
    /// it's aimed at. See `bake::parts::reaches`.
    pub target_reaches: Vec<Option<Direction>>,
    /// Bit per [`Direction`]: sides this state covers completely, which
    /// is the sides any of its parts covers.
    occludes: u8,
    /// Per [`Direction`], by its number: the textures of the faces it
    /// culls against that side. A translucent face hides only against a
    /// face with the same texture (see [`Content::hides`]).
    side_textures: [SideTexture; 6],
    /// The models the state is made of, in order: its own model, then each
    /// of the block's `parts` that matches it. Meshing, light and physics
    /// use the union in `faces`, `collision` and `occludes`; this keeps
    /// which part each came from.
    pub parts: Vec<StatePart>,
    /// The light it gives off: red, green and blue levels, up to
    /// [`MAX_LIGHT`].
    pub light: [u8; 3],
    pub extended_light: bool,
    /// How many levels light loses coming into it, on top of the level
    /// per block it always loses: water's 2 and leaves' 1 dim what's
    /// under them. Up to [`MAX_LIGHT`].
    pub light_filter: u8,
    /// How its faces are drawn, which also decides whether it stops light
    /// and hides the faces next to it.
    pub render: Render,
    /// Set for a fluid: it has no collision, and the crosshair passes
    /// through it. It's kept in a voxel beside its block, not as its
    /// block, and a block placed into it keeps as much as its
    /// `fluid_room`. It flows as this says.
    pub fluid: Option<Fluid>,
    /// How much fluid can share its voxel with it, in [`FULL_FLUID`]
    /// units: all of it for air, none for a full block, some for a block
    /// that doesn't fill its voxel, such as a slab (see `fluid_room` in
    /// `docs/modding.md`).
    pub fluid_room: u16,
    /// Whether placing a block replaces it: air's (which may hold
    /// fluid) and a plant's, from its `replaceable`.
    pub replaceable: bool,
    /// A disposable mark on its support. Even a drill or landing ship
    /// can ignore it, after checking for fluid and missing content.
    pub surface_detail: bool,
    /// What it sounds like: its block's `sounds`, and its materials' for
    /// what that leaves out.
    pub sounds: BlockSounds,
    /// The particles that come off it hit and broken, likewise.
    pub particles: BlockParticles,
    /// The particles it gives off all the time, if any.
    pub gives_off: Option<GivesOff>,
    /// The side it rests on, if its block has a `support` (see
    /// [`Content::support_side`]).
    pub rests_on: Option<Direction>,
    /// What breaking it gives, if its block lists `drops`; left out, its
    /// own item (see [`Content::roll_drops`]).
    pub drops: Option<Vec<BlockDrop>>,
    /// Whether its faces show from behind too: from inside a glass block
    /// or under water.
    pub double_sided: bool,
    /// How hard it is to break, unitless: dirt is about 0.5 and stone
    /// about 1.5. Air's is 0.
    pub hardness: f32,
    /// What it weighs, on the game's weight scale. A whole block of stone
    /// is 2.
    pub weight: f32,
    /// The block's `stats`, worked out for this state.
    pub stats: BTreeMap<String, f32>,
    /// Set for a conduit: the network it's part of, and what it carries.
    pub conduit: Option<Conduit>,
    /// Set for a machine: its ports, buffer, tanks and slots.
    pub machine: Option<Box<Machine>>,
    /// Set for a block with a job on a ship.
    pub ship: Option<Box<ShipPart>>,
    /// Set for a half: the side of its voxel it fills half of. Another
    /// half filling the other side can share its voxel (see
    /// [`Content::combine`]).
    pub half: Option<Direction>,
    /// The material it's mostly made of, by id: its block's `made_of`
    /// (which can be a `#tag`, for any of the materials with it), or the
    /// one that counts most in its hardness.
    pub material: Option<String>,
    /// The tool it needs, its block's or its materials'; `None` breaks by
    /// hand, or with anything held.
    pub tool: Option<BlockTool>,
}

/// A block state that's part of a network: a wire, pipe or tube.
#[derive(Debug, Clone, PartialEq)]
pub struct Conduit {
    /// Index into [`Content::networks`].
    pub network: usize,
    /// Conduits join only those with the same group (or both none).
    pub group: Option<String>,
    /// What it holds, in its solver's units.
    pub capacity: f32,
    /// What it passes on a second, in its solver's units.
    pub throughput: f32,
    /// The hottest fluid it carries ([`Fluid::temperature`]); `None` for
    /// any.
    pub max_temperature: Option<f32>,
    /// The cables it holds through the air to others like it.
    pub spans: Option<Spans>,
}

/// The cables a conduit holds, strung through the air to others of its
/// network kind and group: see [`SpansDef`](schema::SpansDef).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spans {
    /// How far they reach, in blocks.
    pub reach: u32,
    /// The texture whose average color they are, by its layer in the block
    /// texture array.
    pub texture: u32,
    /// How many it holds.
    pub most: u32,
    /// Where they hang from, in blocks from its voxel's corner.
    pub at: Vec3,
    /// How thick they're drawn, in blocks.
    pub thickness: f32,
    /// How far a cable's middle hangs down, as a part of its length.
    pub sag: f32,
}

impl Spans {
    /// Where the cables of one at `pos` hang from, in the world.
    pub fn hangs_at(&self, pos: IVec3) -> DVec3 {
        pos.as_dvec3() + self.at.as_dvec3()
    }

    /// How far a cable to `other` reaches: as far as both do.
    pub fn reach_to(&self, other: &Spans) -> u32 {
        self.reach.min(other.reach)
    }
}

impl Conduit {
    /// Whether it joins `other`: the same network kind and group.
    pub fn joins(&self, other: &Conduit) -> bool {
        self.network == other.network && self.group == other.group
    }

    /// What it passes on in a second, in whole units: its throughput.
    pub fn a_second(&self) -> u64 {
        self.throughput.max(0.0).floor() as u64
    }
}

/// A kind of network, from `networks/<name>.json5`: electric, fluid, item,
/// or one a mod adds on one of the engine's solvers.
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkKind {
    pub id: String,
    pub name: String,
    pub solver: Solver,
    /// What its lines are marked in, if they are.
    pub color: Option<Color>,
}

/// One model in a block state, turned and textured, and where its share
/// of the state's faces and boxes are.
#[derive(Debug, Clone, PartialEq)]
pub struct StatePart {
    /// The model's id.
    pub model: String,
    /// Degrees about X, then Y, then Z.
    pub rotate: [i32; 3],
    /// Its faces, in [`State::faces`].
    pub faces: Range<usize>,
    /// Its boxes, in [`State::collision`].
    pub collision: Range<usize>,
    /// Bit per [`Direction`]: the sides it covers completely.
    pub occludes: u8,
}

/// How much fluid a full cell holds, in the units fluid amounts are counted
/// in. Amounts in the mod files are in blocks, and are turned into these.
pub const FULL_FLUID: u16 = 1000;

/// A fluid's flow and feel, from its block's `fluid` (see `docs/modding.md`),
/// with amounts in [`FULL_FLUID`] units.
#[derive(Debug, Clone, PartialEq)]
pub struct Fluid {
    /// Flow steps a second.
    pub rate: f32,
    /// How fast it flows: the most that passes through an opening, in
    /// blocks a second for each block of it that's wet; and how quickly a
    /// body of it levels.
    pub speed: f32,
    /// The most that falls into the cell below in a step, at least 1.
    pub fall: u16,
    /// The thinnest layer that spreads onto dry ground.
    pub film: u16,
    /// The smallest difference that flows between two cells, at least
    /// [`MIN_RIPPLE`](crate::fluid::MIN_RIPPLE).
    pub ripple: u16,
    /// How fast the player moves in it, as a fraction of walking.
    pub move_speed: f32,
    /// The fog with the eyes inside it.
    pub view_color: Color,
    /// How far you can see from inside it, in blocks.
    pub view_distance: f32,
    /// Blocks a second a film of it loses under open sky (see
    /// `fluid::evaporation`); 0 if it doesn't evaporate.
    pub evaporation: f32,
    /// How hot it is, against what pipes carry
    /// ([`Conduit::max_temperature`]), if it says.
    pub temperature: Option<f32>,
    /// The sound it makes where it flows, looped, by its index in
    /// [`Content::sounds`].
    pub sound: Option<u32>,
}

impl State {
    /// The stat called `name`: `hardness`, `weight` or one of the
    /// block's `stats`.
    pub fn stat(&self, name: &str) -> Option<f32> {
        stat_of(name, self.hardness, self.weight, &self.stats)
    }

    /// Whether it's a fluid.
    pub fn is_fluid(&self) -> bool {
        self.fluid.is_some()
    }

    /// Whether light can't pass through it, and it shades the corners of
    /// faces next to it: true when it's drawn opaque and covers every side.
    pub fn is_opaque(&self) -> bool {
        self.render == Render::Opaque && self.occludes == ALL_SIDES
    }

    /// Whether light can't pass through its `side`, in or out: a side it
    /// covers, unless it's see-through.
    pub fn blocks_light(&self, side: Direction) -> bool {
        self.render == Render::Opaque && self.occludes(side)
    }

    /// Whether it gives off any light.
    pub fn emits_light(&self) -> bool {
        self.light != [0; 3]
    }

    /// Whether this state covers its whole `side`, hiding the neighbour's
    /// face against it.
    pub fn occludes(&self, side: Direction) -> bool {
        self.occludes & side.bit() != 0
    }

    /// The textures of the faces it culls against `side`.
    pub fn side_texture(&self, side: Direction) -> SideTexture {
        self.side_textures[side as usize]
    }
}

/// The textures of the faces a state culls against one of its sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SideTexture {
    /// It has no faces there.
    #[default]
    None,
    /// They all have this texture layer.
    One(u32),
    /// They have different textures.
    Mixed,
}

impl SideTexture {
    /// Whether faces with these textures meeting would look like one
    /// body, so the translucent faces between them can be hidden: the
    /// same texture on both, or no faces on one side to make a seam with.
    /// Mixed textures never match.
    pub fn matches(self, other: SideTexture) -> bool {
        match (self, other) {
            (SideTexture::Mixed, _) | (_, SideTexture::Mixed) => false,
            (SideTexture::None, _) | (_, SideTexture::None) => true,
            (SideTexture::One(a), SideTexture::One(b)) => a == b,
        }
    }
}

/// A model face with the block's rotation and textures applied.
#[derive(Debug, Clone, PartialEq)]
pub struct BakedFace {
    pub vertices: Vec<Vertex>,
    pub normal: Vec3,
    /// The texture's layer in the block texture array.
    pub layer: u32,
    pub cull: Option<Direction>,
    /// The light level it's drawn at, at least, however dark it is: 0 for
    /// one that doesn't glow, and [`MAX_LIGHT`] for one drawn fully lit.
    pub glow: u8,
}

impl BakedFace {
    /// Whether the face is hidden, given which sides of its block are
    /// `covered` (see [`Content::covers`]). Faces with no `cull` side are
    /// never hidden.
    pub fn hidden_by(&self, covered: impl FnOnce(Direction) -> bool) -> bool {
        self.cull.is_some_and(covered)
    }

    /// The face's triangles, as indices into its vertices: one triangle, or
    /// a quad as two counter-clockwise triangles.
    pub fn indices(&self) -> &'static [u32] {
        if self.vertices.len() == 3 {
            &[0, 1, 2]
        } else {
            &[0, 1, 2, 0, 2, 3]
        }
    }
}

/// An item in one particular state: an index into
/// [`Content::item_states`]. Items carry their property values this way, as
/// blocks do, so a birch log and an iron-headed pickaxe are each one value.
#[derive(
    Reflect,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct ItemState(pub u32);

impl ItemState {
    /// An item no loaded mod defines, kept until one does: which it was is
    /// in its data (`ItemData::missing`). It's no state of any content, so
    /// it has no name or weight, does nothing and is in no filter, recipe
    /// or catalog.
    pub const MISSING: Self = Self(u32::MAX);
}

/// An item and the range of [`ItemState`]s it owns.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    /// Sorted by name.
    pub properties: Vec<Property>,
    pub first_state: u32,
    pub state_count: u32,
    /// Every one of it is its own entry in an inventory, never counted
    /// together with others.
    pub unique: bool,
    /// What a copy's data starts as (a unique item's `data`), empty for
    /// none.
    pub data: std::collections::BTreeMap<String, crate::block_entity::Value>,
    /// The bar its slot shows, for a number in its data.
    pub bar: Option<ItemBar>,
    /// Index into [`Content::categories`]; `None` for an item in none.
    pub category: Option<usize>,
    /// What using it does, besides placing its block.
    pub action: Option<ItemAction>,
    /// The id of the script whose `on_use` runs when it's used.
    pub script: Option<String>,
    /// Using it with Shift is its own too, rather than putting it down.
    pub uses_shift: bool,
    /// How much fluid one of it holds, in [`FULL_FLUID`] units, if it's a
    /// fluid container (a bucket; see `fluid_container`).
    pub fluid_capacity: Option<u64>,
    /// Fill irrigated soil to this level, in thousandths of a block.
    pub water_to: Option<u64>,
    /// Placing this item targets the surface of fluids.
    pub place_on_fluid: bool,
    /// The light it gives off in hand, if not its block's.
    pub light: Option<[u8; 3]>,
    pub extended_light: bool,
    /// Its icon is turned over along its rising diagonal in hand
    /// (`flip_in_hand`).
    pub flip_in_hand: bool,
    /// Its icon stands upright in hand (`upright_in_hand`).
    pub upright_in_hand: bool,
    /// What eating it does, if it's food.
    pub food: Option<Food>,
    /// What wearing it does, if it's worn.
    pub wear: Option<Wear>,
    /// What it is as a tool, if it's one.
    pub tool: Option<Tool>,
    /// The parts it's made of, if it's a tool that comes apart.
    pub parts: Vec<item_parts::ItemPart>,
    /// Whether it's the part of a tool that wears out: it has the tool's
    /// durability.
    pub wears: bool,
    /// What it sounds like, where every item doesn't sound the same.
    pub sounds: ItemSounds,
    /// Groups it's in: its file's `tags`, and for a block's item its
    /// block's.
    pub tags: Vec<String>,
    /// The recipes analysing it teaches, by id: every combination of the
    /// recipe files its `teaches` names.
    pub teaches: Vec<String>,
}

/// A bar an item's slot shows, for a number in its data.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemBar {
    /// The number's name in the item's data.
    pub data: String,
    /// What it's called, to show.
    pub name: String,
    /// What the number is when the bar's full.
    pub max: f32,
    pub color: Color,
}

impl Item {
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    /// Every property at its first value.
    pub fn default_state(&self) -> ItemState {
        ItemState(self.first_state)
    }

    /// The state with the given property values, the rest at their
    /// defaults. `None` for a property or value the item doesn't have.
    pub fn state(&self, values: &[(&str, &str)]) -> Option<ItemState> {
        let offset = state_offset(&self.properties, values)?;
        Some(ItemState(self.first_state + offset as u32))
    }
}

/// What an item state is: its name, icon and the block it places.
#[derive(Debug, Clone)]
pub struct ItemStateInfo {
    /// Index into [`Content::items`].
    pub item: usize,
    /// Property name and value, in the item's property order.
    pub values: Vec<(String, String)>,
    pub name: String,
    /// The properties its name fills in, which its tooltip doesn't list
    /// again.
    pub named: Vec<String>,
    /// What it's for, shown under its name, with its property values
    /// filled in, if it says.
    pub description: Option<String>,
    /// The icon's layer in the block texture array.
    pub texture: Option<u32>,
    /// The block it places.
    pub block: Option<BlockState>,
    /// How hard it is, on the same scale as [`State::hardness`]. A block's
    /// item has the hardness of the state it places.
    pub hardness: f32,
    /// What one of it weighs, on the game's weight scale. A block's item
    /// weighs what the
    /// state it places does.
    pub weight: f32,
    /// The item's `stats`, worked out for this state, over those of the
    /// block state it places.
    pub stats: BTreeMap<String, f32>,
}

impl ItemStateInfo {
    /// The stat called `name`: `hardness`, `weight`, or one the item or
    /// the block it places has.
    pub fn stat(&self, name: &str) -> Option<f32> {
        stat_of(name, self.hardness, self.weight, &self.stats)
    }
}

/// A heading items are listed under in the inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub order: i32,
}

/// Everything the mods define, resolved.
#[derive(Resource, Debug, Clone)]
pub struct Content {
    /// In load order.
    pub mods: Vec<ModInfo>,
    /// The mods' files it was baked from, in load order: what a server
    /// sends its clients, and where each side's scripts come from.
    pub sources: Arc<[load::LoadedMod]>,
    /// The images whose bytes are in memory rather than on disk (a mod a
    /// server sent), by asset path; the others load through the asset
    /// server.
    image_bytes: HashMap<String, Arc<[u8]>>,
    /// The bytes of the sound files in memory (a mod a server sent), by
    /// asset path.
    sound_bytes: HashMap<String, Arc<[u8]>>,
    pub materials: BTreeMap<String, Material>,
    /// In block texture array order: texture `i` is layer `i`.
    pub textures: Vec<Texture>,
    pub models: BTreeMap<String, Model>,
    /// Air first, then in load order.
    pub blocks: Vec<Block>,
    pub states: Vec<State>,
    pub items: Vec<Item>,
    pub item_states: Vec<ItemStateInfo>,
    /// In the order the inventory lists them.
    pub categories: Vec<Category>,
    /// Network kinds, in load order.
    pub networks: Vec<NetworkKind>,
    /// Every recipe, templated ones once for each combination of their
    /// materials, in load order.
    pub recipes: Vec<Recipe>,
    /// What fluids do where they meet, in load order.
    pub reactions: Vec<Reaction>,
    /// Particle effects, in load order; [`Self::particle_effect`] finds
    /// one by id.
    pub particles: Vec<ParticleEffect>,
    particle_index: HashMap<String, usize>,
    /// Sound effects (`sounds/`), by index.
    pub sounds: Vec<Sound>,
    sound_index: HashMap<String, u32>,
    /// The sound each [`GameSound`] plays, by its index in
    /// [`Self::sounds`]: the last that `plays` it.
    pub game_sounds: BTreeMap<GameSound, u32>,
    /// Terrain features, by id, which planets name.
    pub features: BTreeMap<String, Feature>,
    /// Biomes, by id, which planets list.
    pub biomes: BTreeMap<String, Biome>,
    /// Saved boxes of blocks, by id, which structure features place.
    pub structures: BTreeMap<String, Structure>,
    /// The planets, in load order. The world is on the one its
    /// `world.json5` names ([`Self::planet`], [`Self::set_planet`]).
    pub planets: Vec<Planet>,
    /// Which of [`Self::planets`] the world is on: the first, until a
    /// world says.
    world_planet: usize,
    /// The star systems (`systems/`), in load order.
    pub systems: Vec<StarSystem>,
    /// The interface's colours: the first theme (`themes/`) loaded, if a
    /// mod has one.
    pub theme: Option<Theme>,
    /// Sets of crack images drawn on a block being mined, as asset paths,
    /// by id; a planet picks one.
    pub crack_sets: BTreeMap<String, Vec<String>>,
    /// The crack images drawn on a block being mined: the set the world's
    /// planet names, or none.
    pub cracks: Vec<String>,
    /// What a new player starts with, by id; a planet picks one
    /// ([`Self::kit`]).
    pub kits: BTreeMap<String, Kit>,
    /// The rules players play by, by id; a planet picks one
    /// ([`Self::player_rules`]).
    pub players: BTreeMap<String, PlayerRules>,
    /// The stats players have beside health (`stats/`), in the order the
    /// HUD shows them.
    pub stats: Vec<StatKind>,
    /// The quests (`quests/`), in load order.
    pub quests: Vec<Quest>,
    /// The clues (`clues/`), in load order.
    pub clues: Vec<Clue>,
    /// The clues reading each block state finds, as indices into
    /// `clues`, in load order.
    pub clues_read: HashMap<BlockState, Vec<usize>>,
    /// The clues analysing each item state finds, as indices into
    /// `clues`, in load order.
    pub clues_analysed: HashMap<ItemState, Vec<usize>>,
    /// What went wrong while loading, one message per problem.
    pub errors: Vec<String>,
    category_index: HashMap<String, usize>,
    network_index: HashMap<String, usize>,
    texture_index: HashMap<String, u32>,
    block_index: HashMap<String, usize>,
    item_index: HashMap<String, usize>,
    recipe_index: HashMap<String, usize>,
    /// Each recipe tag's recipes, as indices into `recipes`, in load order.
    recipe_tags: HashMap<String, Vec<usize>>,
    /// The item states some recipe with each tag takes, sorted.
    recipe_items: HashMap<String, Vec<ItemState>>,
    /// Each pair of fluid blocks that react, both ways round, as an index
    /// into `reactions`.
    reaction_index: HashMap<(usize, usize), usize>,
    quest_index: HashMap<String, usize>,
    clue_index: HashMap<String, usize>,
    /// The [`COMBINED`] block's states, by axis (X, Y, Z): a voxel
    /// holding two halves. `None` if no mod has any halves.
    combined: Option<[BlockState; 3]>,
    /// The stats that some machine's `burns` names: what a shape made from
    /// a block has its share of, so cutting a block doesn't make fuel.
    burnt_stats: BTreeSet<String>,
    /// Every fluid (a block with `fluid`) by id, known before blocks bake:
    /// what a property's `fluids` and a tank's `accepts` pick from.
    fluids: BTreeMap<String, FluidKind>,
}

/// What's known of a fluid before blocks bake.
#[derive(Debug, Clone)]
struct FluidKind {
    irrigates: bool,
    name: String,
    tags: Vec<String>,
}

impl FluidKind {
    fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// The game's `assets` folder, where Bevy looks for it: beside the
/// executable, or (run through cargo) where `BEVY_ASSET_ROOT` says.
pub fn assets_dir() -> PathBuf {
    FileAssetReader::get_base_path().join("assets")
}

/// The base game's and other mods' folder, in [`assets_dir`].
pub fn mods_dir() -> PathBuf {
    assets_dir().join(MODS_DIR)
}

/// Which folder of `assets/` the game loads its mods from: [`MODS_DIR`]
/// unless this says otherwise (`--mods`, a scenario's `mods`, tests'
/// [`TEST_MODS_DIR`]). Read when [`Content`] loads, and again when the
/// mods hot reload (`defaria::mod_reload`).
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct ModsFolder(pub String);

impl Default for ModsFolder {
    fn default() -> Self {
        Self(MODS_DIR.into())
    }
}

impl ModsFolder {
    /// The test mods' folder.
    pub fn test() -> Self {
        Self(TEST_MODS_DIR.into())
    }
}

impl FromWorld for Content {
    fn from_world(world: &mut World) -> Self {
        let folder = world
            .get_resource::<ModsFolder>()
            .cloned()
            .unwrap_or_default();
        let content = Self::load(&folder.0);
        content.log();
        content
    }
}

impl Content {
    /// Logs its errors, and what it loaded.
    pub fn log(&self) {
        for error in &self.errors {
            error!("{error}");
        }
        info!(
            "loaded {} mods: {} blocks ({} states), {} items ({} states), {} textures",
            self.mods.len(),
            self.blocks.len() - 1,
            self.states.len() - 1,
            self.items.len(),
            self.item_states.len(),
            self.textures.len(),
        );
    }

    /// A hash of every block state's and item state's name, in index
    /// order: two sides with the same fingerprint number states the same,
    /// so a state sent between them means the same thing. (FNV-1a, so the
    /// same on every build and platform.)
    pub fn fingerprint(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut add = |text: &str| {
            for byte in text.bytes().chain([0]) {
                hash = (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for state in &self.states {
            add(
                &StateName::new(&self.blocks[state.block].id, state.values.iter().cloned())
                    .to_string(),
            );
        }
        for state in &self.item_states {
            add(
                &StateName::new(&self.items[state.item].id, state.values.iter().cloned())
                    .to_string(),
            );
        }
        hash
    }

    /// Loads every mod in `folder` of `assets/` ([`MODS_DIR`], or another
    /// such as [`TEST_MODS_DIR`]).
    pub fn load(folder: &str) -> Self {
        let (mods, mut errors) = load::read_mods(&assets_dir().join(folder), folder);
        let mut content = Self::from_mods(mods);
        errors.append(&mut content.errors);
        content.errors = errors;
        content
    }

    /// Loads mods already in memory.
    pub fn from_mods(mods: Vec<load::ModFiles>) -> Self {
        let mut errors = Vec::new();
        let ordered = load::order(mods, &mut errors);
        let mut content = bake::bake(ordered, &mut errors);
        let (mut problems, warnings) = recipe::check_recipe_machines(&content);
        errors.append(&mut problems);
        for warning in warnings {
            warn!("{warning}");
        }
        content.errors = errors;
        content
    }

    pub fn texture(&self, id: &str) -> Option<u32> {
        self.texture_index.get(id).copied()
    }

    /// The terrain feature `id` (`mod:name`).
    pub fn feature(&self, id: &str) -> Option<&Feature> {
        self.features.get(id)
    }

    pub fn block(&self, id: &str) -> Option<&Block> {
        self.block_index.get(id).map(|&i| &self.blocks[i])
    }

    /// The block's default state.
    pub fn default_state(&self, id: &str) -> Option<BlockState> {
        self.block(id).map(Block::default_state)
    }

    /// Block `id`'s state with these property values, the rest at their
    /// defaults. `None` for a block, property or value that isn't there.
    pub fn block_state(&self, id: &str, values: &[(&str, &str)]) -> Option<BlockState> {
        self.block(id)?.state(values)
    }

    /// What `state` looks like. Air for a state that doesn't exist.
    pub fn state(&self, state: BlockState) -> &State {
        self.states.get(state.0 as usize).unwrap_or(&self.states[0])
    }

    /// Whether `neighbour`, next to `block` on its `side`, hides that
    /// side, so the block's faces culled against it aren't drawn. It must
    /// cover the side facing the block, and then:
    ///
    /// - an opaque block hides it, unless it's a fluid and the face is a
    ///   solid opaque block's: you can be inside a fluid, so the floor and
    ///   walls of a lava pool stay drawn. Any other face against lava
    ///   (water, glass, leaves) is hidden, so only one face is drawn there,
    ///   and between two different opaque fluids the one with the higher
    ///   block number keeps its face;
    /// - a translucent one hides only the same block's translucent faces,
    ///   and only where the faces that meet have the same texture (water
    ///   against water, red glass against red glass), so a seam shows
    ///   between red and blue stained glass (see [`SideTexture::matches`]);
    /// - a cut-out one hides nothing.
    pub fn hides(&self, block: BlockState, neighbour: BlockState, side: Direction) -> bool {
        let (own, next) = (self.state(block), self.state(neighbour));
        next.occludes(side.opposite())
            && match next.render {
                Render::Opaque => {
                    !next.is_fluid()
                        || next.block == own.block
                        || own.render != Render::Opaque
                        || (own.is_fluid() && own.block < next.block)
                }
                Render::Cutout => false,
                Render::Translucent => {
                    next.block == own.block
                        && own.render == Render::Translucent
                        && own
                            .side_texture(side)
                            .matches(next.side_texture(side.opposite()))
                }
            }
    }

    /// The network kind with this id, as an index into
    /// [`Content::networks`].
    pub fn network(&self, id: &str) -> Option<usize> {
        self.network_index.get(id).copied()
    }

    /// What `state` carries, if it's a conduit.
    pub fn conduit(&self, state: BlockState) -> Option<&Conduit> {
        self.state(state).conduit.as_ref()
    }

    /// The cables `state` holds, if it's a conduit that does.
    pub fn spans(&self, state: BlockState) -> Option<Spans> {
        self.conduit(state)?.spans
    }

    /// Whether two conduits, one on the other, are of one mast: both hold
    /// cables, and they join. Its cables hang from the top one.
    pub fn same_mast(&self, a: BlockState, b: BlockState) -> bool {
        match (self.conduit(a), self.conduit(b)) {
            (Some(a), Some(b)) => a.spans.is_some() && b.spans.is_some() && a.joins(b),
            _ => false,
        }
    }

    /// The top of the mast that the conduit at `pos` is part of, where
    /// `state_at` says what's there.
    pub fn mast_top(
        &self,
        mut pos: IVec3,
        state_at: impl Fn(IVec3) -> Option<BlockState>,
    ) -> IVec3 {
        while let (Some(here), Some(above)) = (state_at(pos), state_at(pos + IVec3::Y))
            && self.same_mast(here, above)
        {
            pos.y += 1;
        }
        pos
    }

    /// What `state`'s block keeps loaded around its chunk, if it's a
    /// chunk loader.
    pub fn loads_chunks(&self, state: BlockState) -> Option<LoadsChunks> {
        self.block_of(state).loads_chunks
    }

    /// The block put where a survival player dies on the world's planet,
    /// holding what they carried. `None` if it names none, and dying keeps
    /// everything.
    pub fn grave(&self) -> Option<BlockState> {
        self.planet()?.grave
    }

    /// Whether players can mine `state`'s block, with the right tool.
    pub fn is_mineable(&self, state: BlockState) -> bool {
        self.block_of(state).mineable
    }

    /// What `state`'s block does to a survival player in it or touching
    /// it, if anything.
    pub fn contact(&self, state: BlockState) -> Option<&hazard::Contact> {
        self.block_of(state).contact.as_ref()
    }

    /// Whether `state` is a gravestone's.
    pub fn is_grave(&self, state: BlockState) -> bool {
        self.block_of(state).grave
    }

    /// The block an item a player puts down lies there as on the world's
    /// planet. `None` if its players can't.
    pub fn lays(&self) -> Option<BlockState> {
        self.default_state(self.player_rules().lays.as_ref()?)
    }

    /// Whether `state` holds an item a player put down.
    pub fn is_laid_item(&self, state: BlockState) -> bool {
        self.block_of(state).laid_item
    }

    /// Whether using `state` sets the player's respawn point.
    pub fn is_respawn(&self, state: BlockState) -> bool {
        self.block_of(state).respawn
    }

    /// Whether at least one soil accepts this fluid in a watering can.
    pub fn irrigates(&self, id: &str) -> bool {
        self.fluids.get(id).is_some_and(|kind| kind.irrigates)
    }

    /// What a full block of the fluid `id` weighs, wherever it is.
    pub fn fluid_weight(&self, id: &str) -> f32 {
        (self.default_state(id)).map_or(0.0, |state| self.state(state).weight)
    }

    /// Whether using `state` (right click, without Shift) is the block's,
    /// before what's in hand: a machine with a screen opens it, a
    /// gravestone gives back what it holds, a respawn block sets the
    /// player's respawn point, and a launch pad's controls show what the
    /// ship on it adds up to. (A scripted block's `on_use` is the
    /// scripts'.)
    pub fn opens_on_use(&self, state: BlockState) -> bool {
        self.machine(state).is_some_and(crate::machine::has_screen)
            || self.is_grave(state)
            || self.is_respawn(state)
            || self.is_launch_control(state)
    }

    /// The block `state` is a state of.
    pub fn block_of(&self, state: BlockState) -> &Block {
        &self.blocks[self.state(state).block]
    }

    /// Forgets a block's id, as if it hadn't loaded. Returns whether it
    /// was there.
    #[cfg(any(test, feature = "test-support"))]
    pub fn forget_block(&mut self, id: &str) -> bool {
        self.block_index.remove(id).is_some()
    }

    /// When health's bar warns the player, on the planet they're on.
    pub fn health_warns(&self) -> Option<StatWarns> {
        let health = &self.player_rules().health;
        // Checked as it loaded.
        stat::bake_warns("health.warns", health.warns.as_ref()?, health.max).ok()
    }

    /// What the screen flashes as the player's hurt, if they say.
    pub fn hurt_flash(&self) -> Option<Color> {
        let flash = self.player_rules().health.flash.as_ref()?;
        bake::hex_color("health.flash", flash).ok()
    }

    /// The stat (`stats/`) with this id.
    pub fn stat(&self, id: &str) -> Option<&StatKind> {
        self.stats.iter().find(|stat| stat.id == id)
    }

    /// Quest `id`'s index in [`Self::quests`].
    pub fn quest_index(&self, id: &str) -> Option<usize> {
        self.quest_index.get(id).copied()
    }

    /// Quest `id`.
    pub fn quest(&self, id: &str) -> Option<&Quest> {
        self.quest_index(id).map(|i| &self.quests[i])
    }

    /// Clue `id`'s index in [`Self::clues`].
    pub fn clue_index(&self, id: &str) -> Option<usize> {
        self.clue_index.get(id).copied()
    }

    /// Clue `id`.
    pub fn clue(&self, id: &str) -> Option<&Clue> {
        self.clue_index(id).map(|i| &self.clues[i])
    }

    fn add_clue(&mut self, clue: Clue) {
        self.clue_index.insert(clue.id.clone(), self.clues.len());
        self.clues.push(clue);
    }

    fn add_quest(&mut self, quest: Quest) {
        self.quest_index.insert(quest.id.clone(), self.quests.len());
        self.quests.push(quest);
    }

    /// What `item` is as a tool, if it's one.
    pub fn tool(&self, item: ItemState) -> Option<ToolStats<'_>> {
        use crate::durability::wear_units;
        let tool = self.item_of(item)?.tool.as_ref()?;
        let stats = &self.item_state(item)?.stats;
        Some(ToolStats {
            kinds: &tool.kinds,
            damage: stats.get(TOOL_DAMAGE).copied().unwrap_or(0.0),
            interval: stats
                .get(TOOL_INTERVAL)
                .copied()
                .unwrap_or_else(|| self.player_rules().hand.interval),
            level: stats.get(TOOL_LEVEL).copied().unwrap_or(0.0),
            durability: self.durability(item),
            wear: wear_units(tool.wear),
            steady: tool.steady,
            heat: tool.heat.as_ref().map(|heat| HeatStats {
                heating: stats.get(TOOL_HEATING).copied().unwrap_or(0.0),
                cooling: stats.get(TOOL_COOLING).copied().unwrap_or(0.0),
                hot: heat.hot,
                speed: heat.speed,
                vent: heat.vent,
            }),
        })
    }

    /// How much wear `item` takes before it breaks, if it wears: a tool
    /// with a durability, or the part one wears out by
    /// ([`Item::wears`]).
    pub fn durability(&self, item: ItemState) -> Option<u32> {
        let uses = self.item_state(item)?.stats.get(TOOL_DURABILITY)?;
        let own = self.item_of(item)?;
        (own.tool.is_some()
            || own.wears
            || (own.unique
                && self
                    .item_state(item)?
                    .stat(crate::portable::CAPACITY)
                    .is_some()))
        .then(|| crate::durability::wear_units(*uses).max(1))
    }

    /// Whether `item` wears ([`Content::durability`]).
    pub fn item_wears(&self, item: ItemState) -> bool {
        self.durability(item).is_some()
    }

    /// How `item` looks as it heats up, if it's a tool that does.
    pub fn heat_look(&self, item: ItemState) -> Option<&HeatLook> {
        let heat = self.item_of(item)?.tool.as_ref()?.heat.as_ref()?;
        Some(&heat.look)
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.item_index.get(id).map(|&i| &self.items[i])
    }

    /// The item's default state.
    pub fn default_item(&self, id: &str) -> Option<ItemState> {
        self.item(id).map(Item::default_state)
    }

    /// What item `id`'s default state is.
    #[cfg(any(test, feature = "test-support"))]
    pub fn default_item_info(&self, id: &str) -> Option<&ItemStateInfo> {
        self.item_state(self.default_item(id)?)
    }

    /// What an [`ItemState`] is. `None` for one past the end, which a stale
    /// state from other content could be.
    pub fn item_state(&self, state: ItemState) -> Option<&ItemStateInfo> {
        self.item_states.get(state.0 as usize)
    }

    /// The item an [`ItemState`] is a state of.
    pub fn item_of(&self, state: ItemState) -> Option<&Item> {
        self.item_state(state).map(|info| &self.items[info.item])
    }

    /// The category an item state is listed under, if any.
    pub fn item_category(&self, state: ItemState) -> Option<&Category> {
        self.categories.get(self.item_of(state)?.category?)
    }

    /// The display name of an [`ItemState`].
    pub fn item_name(&self, state: ItemState) -> Option<&str> {
        self.item_state(state).map(|info| info.name.as_str())
    }

    /// An item's name with the values of the properties its name doesn't
    /// already give, to tell its states apart in one line: `Stone Pickaxe
    /// (Handle: Birch)`.
    pub fn item_full_name(&self, state: ItemState) -> Option<String> {
        let info = self.item_state(state)?;
        let item = &self.items[info.item];
        let mut values = Vec::new();
        for ((name, value), property) in info.values.iter().zip(&item.properties) {
            if info.named.contains(name) {
                continue;
            }
            if let Some(value) = property.display_value(value, self) {
                values.push(format!("{}: {value}", property.display_name()));
            }
        }
        Some(if values.is_empty() {
            info.name.clone()
        } else {
            format!("{} ({})", info.name, values.join(", "))
        })
    }

    /// What an item's tooltip says: its name, then the values of the
    /// properties its name doesn't already give (`Handle: Oak`), then its
    /// description.
    pub fn item_tooltip(&self, state: ItemState) -> Option<String> {
        let info = self.item_state(state)?;
        let item = &self.items[info.item];
        let mut lines = vec![info.name.clone()];
        for ((name, value), property) in info.values.iter().zip(&item.properties) {
            debug_assert_eq!(name, &property.name);
            if info.named.contains(name) {
                continue;
            }
            if let Some(value) = property.display_value(value, self) {
                lines.push(format!("{}: {value}", property.display_name()));
            }
        }
        lines.extend(self.item_about(state));
        Some(lines.join("\n"))
    }

    /// What's said of an item under its name: its description, and what
    /// wearing it does.
    pub fn item_about(&self, state: ItemState) -> Option<String> {
        let description = self.item_state(state)?.description.clone();
        let lines: Vec<_> = description
            .into_iter()
            .chain(self.wear_text(state))
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// The name `item` is saved under: its id, with the values of its
    /// properties if it has any (`defaria:log[wood=defaria:hushwood]`).
    /// `None` for a state that doesn't exist.
    pub fn saved_item_name(&self, item: ItemState) -> Option<String> {
        let state = self.item_state(item)?;
        Some(StateName::new(&self.items[state.item].id, state.values.iter().cloned()).to_string())
    }

    /// The item state saved as `name` (see [`Content::saved_item_name`]).
    /// An item whose properties changed, or whose name doesn't parse, comes
    /// back as its default state; one that's gone doesn't come back, nor
    /// does one of a material or fluid its item doesn't come in (the mod
    /// with that one is gone, say): it may be itself again.
    pub fn saved_item(&self, name: &str) -> Option<ItemState> {
        let Ok(parsed) = StateName::parse(name) else {
            return self.default_item(StateName::id_of(name));
        };
        let item = self.item(&parsed.id)?;
        if value_gone(&item.properties, &parsed) {
            return None;
        }
        Some(
            item.state(&parsed.pairs())
                .unwrap_or_else(|| item.default_state()),
        )
    }

    /// The bytes of the image at asset path `path`, if they're in memory
    /// (a mod a server sent) rather than on disk.
    pub fn image_bytes(&self, path: &str) -> Option<&Arc<[u8]>> {
        self.image_bytes.get(path)
    }

    /// The bytes of the sound file at asset path `path`, if they're in
    /// memory (a mod a server sent) rather than on disk.
    pub fn sound_bytes(&self, path: &str) -> Option<&Arc<[u8]>> {
        self.sound_bytes.get(path)
    }

    /// The particle effect with id `id`, as an index into
    /// [`Content::particles`].
    pub fn particle_effect(&self, id: &str) -> Option<u32> {
        self.particle_index.get(id).map(|&index| index as u32)
    }

    /// The sound with id `id`, as an index into [`Content::sounds`].
    pub fn sound(&self, id: &str) -> Option<u32> {
        self.sound_index.get(id).copied()
    }

    /// The sound `event` plays, if a sound `plays` it.
    pub fn game_sound(&self, event: GameSound) -> Option<u32> {
        self.game_sounds.get(&event).copied()
    }

    /// The sound `event` plays when it's `item` it happens to: the item's
    /// own, or the one every item has ([`game_sound`](Self::game_sound)).
    pub fn item_sound(&self, item: ItemState, event: GameSound) -> Option<u32> {
        (self.item_of(item))
            .and_then(|item| item.sounds.get(event))
            .or_else(|| self.game_sound(event))
    }

    /// The mods' files whose scripts load on `side`, in load order.
    pub fn sources_on(&self, side: crate::script::Side) -> Vec<load::LoadedMod> {
        (self.sources.iter())
            .filter(|m| m.manifest.side.runs_on(side))
            .cloned()
            .collect()
    }

    /// Every image some texture uses, as asset paths, each once.
    pub fn image_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self
            .textures
            .iter()
            .flat_map(|texture| texture.layers.iter().map(|layer| layer.image.clone()))
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }
}

/// Whether `name` gives one of `properties` a material or fluid it doesn't
/// have.
pub fn value_gone(properties: &[Property], name: &StateName) -> bool {
    name.pairs().iter().any(|(key, value)| {
        (properties.iter()).any(|property| property.name == *key && lacks_value(property, value))
    })
}

/// Whether `property` is of materials or fluids, and `value` is one it
/// doesn't have.
pub fn lacks_value(property: &Property, value: &str) -> bool {
    (property.materials || property.fluids) && !property.values.iter().any(|v| v == value)
}

/// Checks a mod id: lowercase ASCII letters, digits and `_`.
pub fn check_namespace(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "`{id}` must be lowercase letters, digits and `_` only"
        ))
    }
}

/// The name in an id, given a file path without its extension.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

/// Checks a relative name, including optional organizational folders.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.')
                })
        });
    if ok {
        Ok(())
    } else {
        Err(format!(
            "`{name}` must be `/`-separated lowercase letters, digits, `_`, `-` and `.`"
        ))
    }
}

/// `values` (property, value), each checked against `properties`, a
/// material's or fluid's id with no mod given `namespace`. An error says
/// what's wrong after the block's or item's name (`has no property ...`).
pub fn property_values<'a>(
    properties: &[Property],
    values: impl IntoIterator<Item = (&'a String, &'a String)>,
    namespace: &str,
) -> Result<Vec<(String, String)>, String> {
    values
        .into_iter()
        .map(|(name, value)| {
            let property = properties
                .iter()
                .find(|p| &p.name == name)
                .ok_or_else(|| format!("has no property `{name}`"))?;
            let value = property.qualified(value, namespace)?;
            if !property.values.contains(&value) {
                return Err(format!("has no `{name}` of `{value}`"));
            }
            Ok((name.clone(), value))
        })
        .collect()
}

/// Owned (property, value) pairs as the borrowed ones
/// [`Block::state`] and [`Item::state`] take.
pub fn str_pairs(values: &[(String, String)]) -> Vec<(&str, &str)> {
    values
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect()
}

/// The block state a definition names by its `block` and the values of
/// the `properties` it doesn't leave at their defaults, from mod
/// `namespace` (a material property's value is a material id, which can
/// leave out the mod when it's `namespace`).
pub(crate) fn block_state(
    block: &str,
    properties: &BTreeMap<String, String>,
    namespace: &str,
    content: &Content,
) -> Result<BlockState, String> {
    let id = qualify(block, namespace)?;
    let block = content
        .block(&id)
        .ok_or_else(|| format!("no block `{id}`"))?;
    let pairs = property_values(&block.properties, properties, namespace)
        .map_err(|error| format!("block `{id}` {error}"))?;
    Ok(block
        .state(&str_pairs(&pairs))
        .expect("every value checked"))
}

/// The full id a reference in mod `namespace` means: `name` is
/// `namespace:name`, and `other:name` stays as it is.
pub fn qualify(reference: &str, namespace: &str) -> Result<String, String> {
    // A block a shape made: `slab(stone)` is `<mod>:slab(<mod>:stone)`.
    if let Some((shape, block)) = shaped_parts(reference) {
        return Ok(shaped_id(
            &qualify(shape, namespace)?,
            &qualify(block, namespace)?,
        ));
    }
    let (namespace, name) = reference.split_once(':').unwrap_or((namespace, reference));
    check_namespace(namespace)?;
    check_name(name)?;
    if name.contains('/') {
        return Err(format!(
            "use just the filename in `{reference}`, without folders"
        ));
    }
    Ok(format!("{namespace}:{name}"))
}

/// The test mods' content ([`TEST_MODS_DIR`]: the `fixture` mod), loaded
/// from disk once and shared by every test. Tests play with it rather
/// than the base game, so curating the game's content never breaks them.
#[cfg(any(test, feature = "test-support"))]
pub fn fixture() -> &'static Content {
    static FIXTURE: std::sync::OnceLock<Content> = std::sync::OnceLock::new();
    FIXTURE.get_or_init(|| {
        let content = Content::load(TEST_MODS_DIR);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content
    })
}

/// The array layer of fixture texture `fixture:<name>`: the first tile
/// baked from it, which for a texture with inputs is the one the first
/// block using it has in its default state.
#[cfg(any(test, feature = "test-support"))]
pub fn fixture_texture(name: &str) -> u32 {
    let id = format!("fixture:{name}");
    fixture()
        .textures
        .iter()
        .position(|t| t.template == id)
        .unwrap_or_else(|| panic!("no texture {id}")) as u32
}

/// The default state of fixture block `fixture:<name>`.
#[cfg(any(test, feature = "test-support"))]
pub fn block(name: &str) -> BlockState {
    block_with(name, &[])
}

/// The state of fixture block `fixture:<name>` with these property
/// values, the rest at their defaults.
#[cfg(any(test, feature = "test-support"))]
pub fn block_with(name: &str, values: &[(&str, &str)]) -> BlockState {
    let id = qualify(name, "fixture").unwrap_or_else(|error| panic!("{error}"));
    fixture()
        .block_state(&id, values)
        .unwrap_or_else(|| panic!("no block fixture:{name} with {values:?}"))
}

/// Fixture slab `fixture:<name>` (`slab(stone)`, `vertical_slab(planks)`,
/// ...) filling `half` of its voxel, its other properties at their
/// defaults.
#[cfg(any(test, feature = "test-support"))]
pub fn slab(name: &str, half: &str) -> BlockState {
    block_with(name, &[("half", half)])
}

/// The fixture's dirt with grass on it, its terrain's top.
#[cfg(any(test, feature = "test-support"))]
pub fn grass() -> BlockState {
    block_with("soil", &[("turf", "fixture:grass")])
}

/// The fixture's item for plain dirt: soil, no turf.
#[cfg(any(test, feature = "test-support"))]
pub fn dirt_item() -> ItemState {
    fixture()
        .item("fixture:soil")
        .and_then(|item| item.state(&[("soil", "fixture:dirt")]))
        .expect("no dirt item")
}

/// The fixture's sand.
#[cfg(any(test, feature = "test-support"))]
pub fn sand() -> BlockState {
    block_with("soil", &[("soil", "fixture:sand")])
}

/// A model with one face, on top of the block, in slot `side`, which
/// falls back to `all`. It covers only its top.
#[cfg(any(test, feature = "test-support"))]
pub const QUAD: &str = r#"{
    slots: { all: null, side: "all" },
    occludes: ["up"],
    faces: [{
        texture: "side", cull: "up",
        vertices: [
            { pos: [0, 1, 1], uv: [0, 1] },
            { pos: [1, 1, 1], uv: [1, 1] },
            { pos: [1, 1, 0], uv: [1, 0] },
            { pos: [0, 1, 0], uv: [0, 0] },
        ],
    }],
}"#;

/// A model with a top face in slot `top` and a bottom face in slot
/// `bottom`, neither culled. It covers nothing.
#[cfg(any(test, feature = "test-support"))]
const PAIR: &str = r#"{
    slots: { top: null, bottom: null },
    faces: [
        {
            texture: "top",
            vertices: [
                { pos: [0, 1, 1], uv: [0, 1] },
                { pos: [1, 1, 1], uv: [1, 1] },
                { pos: [1, 1, 0], uv: [1, 0] },
                { pos: [0, 1, 0], uv: [0, 0] },
            ],
        },
        {
            texture: "bottom",
            vertices: [
                { pos: [0, 0, 0], uv: [0, 1] },
                { pos: [1, 0, 0], uv: [1, 1] },
                { pos: [1, 0, 1], uv: [1, 0] },
                { pos: [0, 0, 1], uv: [0, 0] },
            ],
        },
    ],
}"#;

/// Mod `test`, in memory: image `a`, material `grey`, textures `a`, `b` and
/// `c`, models `quad` ([`QUAD`]) and `pair`, plus `files`.
#[cfg(any(test, feature = "test-support"))]
pub fn test_mod(files: &[(&str, &str)]) -> Content {
    let mut all = vec![
        ("images/a.png", ""),
        (
            "materials/grey.json5",
            r##"{ palette: ["#000000", "#ffffff"], hardness: 1, weight: 1000 }"##,
        ),
        (
            "textures/a.json5",
            r#"{ layers: [{ image: "a", material: "grey" }] }"#,
        ),
        (
            "textures/b.json5",
            r##"{ layers: [{ image: "a", palette: ["#ff0000", "#00ff00", "#0000ff"] }] }"##,
        ),
        (
            "textures/c.json5",
            r##"{ layers: [{ image: "a", palette: ["#000000", "#00ff00"] }] }"##,
        ),
        ("models/quad.json5", QUAD),
        ("models/pair.json5", PAIR),
    ];
    all.extend_from_slice(files);
    Content::from_mods(vec![load::ModFiles::new(
        "mods/test",
        r#"{ id: "test", name: "Test" }"#,
        &all,
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_item_names_round_trip_and_bad_ones_fall_back() {
        let content = fixture();
        for i in 0..content.item_states.len() {
            let item = ItemState(i as u32);
            let name = content.saved_item_name(item).unwrap();
            assert_eq!(content.saved_item(&name), Some(item), "{name}");
        }
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        for bad in ["fixture:pickaxe[head=fixture:iron", "fixture:pickaxe[head]"] {
            assert_eq!(content.saved_item(bad), Some(pickaxe), "{bad}");
        }
        for gone in ["gone:thing[a=b]", "fixture:pickaxe[head=nope]"] {
            assert_eq!(content.saved_item(gone), None, "{gone}");
        }
    }

    #[test]
    fn along_picks_the_largest_component() {
        assert_eq!(Direction::along(Vec3::new(0.1, -0.9, 0.3)), Direction::Down);
        assert_eq!(Direction::along(Vec3::new(0.8, 0.5, -0.3)), Direction::East);
        assert_eq!(
            Direction::along(Vec3::new(-0.2, 0.1, -0.7)),
            Direction::North
        );
        assert_eq!(Direction::along(Vec3::new(-0.7, 0.0, 0.2)), Direction::West);
        assert_eq!(Direction::along(Vec3::new(0.0, 0.0, 1.0)), Direction::South);
        assert_eq!(Direction::along(Vec3::new(0.0, 0.5, 0.0)), Direction::Up);
        // Ties go to Y, then X.
        assert_eq!(Direction::along(Vec3::new(0.7, -0.7, 0.0)), Direction::Down);
        assert_eq!(Direction::along(Vec3::new(0.0, 0.7, -0.7)), Direction::Up);
        assert_eq!(Direction::along(Vec3::new(-0.7, 0.0, 0.7)), Direction::West);
    }

    #[test]
    fn references_are_qualified_with_their_mod() {
        assert_eq!(qualify("stone", "fixture").unwrap(), "fixture:stone");
        assert!(qualify("ores/iron", "x").is_err());
        assert_eq!(qualify("other:stone", "fixture").unwrap(), "other:stone");
        for bad in ["Stone", "a b", "", "x:", ":y", "a//b", "../up", "a:b:c"] {
            assert!(qualify(bad, "fixture").is_err(), "{bad}");
        }
    }

    #[test]
    fn directions_point_out_of_their_side() {
        assert_eq!(Direction::Up.normal(), IVec3::Y);
        assert_eq!(Direction::South.normal(), IVec3::Z);
        assert_eq!(Direction::East.normal(), IVec3::X);
        for d in Direction::ALL {
            assert_eq!(d.opposite().normal(), -d.normal());
            assert_eq!(Direction::from_normal(d.normal()), Some(d));
        }
        assert_eq!(Direction::from_normal(IVec3::ONE), None);
    }

    /// The base game, from `assets/mods`, loads with no errors, with a
    /// planet and cracks, and no kit: new players start with nothing.
    #[test]
    fn the_base_game_loads_cleanly() {
        let content = Content::load(MODS_DIR);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(content.mods[0].id, "defaria");
        assert_eq!(content.planet().unwrap().id, "defaria:home");
        assert_eq!(content.cracks.len(), 10);
        assert_eq!(content.cracks[0], "mods/defaria/images/cracks/stage_0.png");
        assert!(content.kit().is_none());
    }

    /// A plant's planes are two faces back to back, and each shows the same
    /// bit of its texture at the same place, so a flower stays as it is as
    /// you walk round it rather than turning over as you pass its edge.
    #[test]
    fn plants_look_the_same_from_both_sides() {
        let corners = |face: &BakedFace| {
            let mut at: Vec<[u32; 3]> = (face.vertices.iter())
                .map(|v| v.pos.to_array().map(f32::to_bits))
                .collect();
            at.sort();
            at
        };
        for folder in [MODS_DIR, TEST_MODS_DIR] {
            let content = Content::load(folder);
            let mut pairs = 0;
            for state in content.states.iter().filter(|s| s.render == Render::Cutout) {
                for (i, front) in state.faces.iter().enumerate() {
                    let backs = state.faces[i + 1..].iter().filter(|back| {
                        back.normal.dot(front.normal) < -0.99 && corners(back) == corners(front)
                    });
                    for back in backs {
                        pairs += 1;
                        for v in &front.vertices {
                            let behind = back.vertices.iter().find(|b| b.pos == v.pos).unwrap();
                            assert_eq!(
                                (behind.uv, back.layer),
                                (v.uv, front.layer),
                                "{} turns over at {}",
                                state.name,
                                v.pos
                            );
                        }
                    }
                }
            }
            assert!(pairs > 0, "no plants in {folder}");
        }
    }

    #[test]
    fn the_base_games_moss_hugs_the_ground_and_milkcaps_are_a_snack() {
        let base = Content::load(MODS_DIR);
        let moss = base.state(base.default_state("defaria:velvet_moss").unwrap());
        assert!(moss.collision.is_empty());
        assert!(!moss.target.is_empty());
        assert!(moss.target.iter().all(|b| b.max.y <= 3.0 / 16.0));
        assert!(!moss.faces.is_empty());
        for face in &moss.faces {
            assert!(face.vertices.iter().all(|v| v.pos.y <= 3.0 / 16.0));
        }
        let cap = base.item("defaria:milkcap").unwrap().food.as_ref().unwrap();
        assert_eq!(cap.feeds, [("defaria:hunger".to_string(), 8.0)]);
    }

    #[test]
    fn pick_heads_and_drill_bits_set_the_pace_on_greystone() {
        use crate::mining::{FULL_DAMAGE, damage_share, hit_rule, hit_wear, wear_for};
        use crate::tool_heat::{ToolHeats, pace};

        let content = Content::load(MODS_DIR);
        let rock = content.default_state("defaria:stone").unwrap();
        let hardness = content.state(rock).hardness;
        let mine = |item| {
            let held = Some(item);
            let share = damage_share(hit_rule(&content, rock, held).unwrap(), hardness);
            let wear = hit_wear(&content, rock, held);
            let hits = FULL_DAMAGE.div_ceil(share);
            let last = FULL_DAMAGE - (hits - 1) * share;
            let cost = u32::from(hits - 1) * wear + wear_for(&content, held, wear, last, hardness);
            (hits, cost)
        };
        let pick = content.item("defaria:pickaxe").unwrap();
        let drill = content.item("defaria:drill").unwrap();
        let starter = content.default_item("defaria:pickaxe").unwrap();
        assert_eq!(mine(starter), (7, 2800));
        assert_eq!(content.tool(starter).unwrap().interval, 0.225);

        let close = |a: f32, b: f32| assert!((a - b).abs() < 1e-5, "{a} != {b}");
        for (metal, seconds, damage, life, swings, drilling) in [
            ("defaria:brindle", 0.243, 0.38, 1000, 4, (5, 1184)),
            ("defaria:luma", 0.225, 0.5, 460, 3, (4, 900)),
            ("defaria:veyrite", 0.207, 0.62, 1500, 3, (4, 726)),
        ] {
            let item = pick.state(&[("head", metal)]).unwrap();
            let tool = content.tool(item).unwrap();
            close(tool.interval, seconds);
            close(tool.damage, damage);
            assert_eq!(mine(item), (swings, u32::from(swings) * 400));
            assert_eq!(tool.durability, Some(life * 1000));

            for (body, heating) in [
                ("defaria:brindle", 0.22),
                ("defaria:luma", 0.16),
                ("defaria:veyrite", 0.18),
            ] {
                let item = drill.state(&[("bit", metal), ("body", body)]).unwrap();
                let bit = content.tool(item).unwrap();
                close(bit.interval, seconds * 0.4);
                close(bit.damage / bit.interval, damage / seconds * 2.0);
                assert_eq!(mine(item), drilling);
                assert_eq!(bit.durability, tool.durability);
                let mut heats = ToolHeats::default();
                let first = heats.work(&content, item, bit.interval).unwrap();
                close(first.heat, heating * bit.interval);
                heats.add(&content, item, 0.5);
                let hot = pace(&content, Some(item), Some(&heats), false).unwrap();
                close(hot.seconds, bit.interval / 1.9);
            }
        }
    }

    #[test]
    fn a_cold_chainsaw_outcuts_an_axe_of_the_same_metal() {
        let content = Content::load(MODS_DIR);
        let axe = content.item("defaria:axe").unwrap();
        let saw = content.item("defaria:chainsaw").unwrap();
        for metal in ["defaria:brindle", "defaria:luma", "defaria:veyrite"] {
            let head = content
                .tool(axe.state(&[("head", metal)]).unwrap())
                .unwrap();
            let chain = content
                .tool(saw.state(&[("chain", metal)]).unwrap())
                .unwrap();
            let ratio = (chain.damage / chain.interval) / (head.damage / head.interval);
            assert!((ratio - 3.2).abs() < 1e-5, "{metal}: {ratio}");
            assert_eq!((head.wear, chain.wear), (600, 360));
        }
    }

    #[test]
    fn veyrite_needs_a_metal_pick_in_every_host_rock() {
        use crate::mining::{Blocked, hit_rule};
        let content = Content::load(MODS_DIR);
        let stone = content.block("defaria:stone").unwrap();
        let pick = content.item("defaria:pickaxe").unwrap();
        let rocks = [
            "defaria:greystone",
            "defaria:ivrel",
            "defaria:roskar",
            "defaria:duskrock",
        ];
        let metals = ["defaria:luma", "defaria:brindle", "defaria:veyrite"];
        for rock in rocks {
            for ore in metals {
                let block = stone.state(&[("rock", rock), ("ore", ore)]).unwrap();
                for head in rocks.into_iter().chain(metals) {
                    let tool = pick.state(&[("head", head)]).unwrap();
                    let result = hit_rule(&content, block, Some(tool));
                    if ore == "defaria:veyrite" && rocks.contains(&head) {
                        assert_eq!(result, Err(Blocked::Level), "{rock} {ore} {head}");
                    } else {
                        assert!(result.is_ok(), "{rock} {ore} {head} {result:?}");
                    }
                }
            }
        }
    }

    /// With nothing but bare hands, a new player of the base game can get a
    /// rock pickaxe, axe and shovel from what the land has, by hand alone,
    /// and with those, before any furnace, what's made of the leaves an axe
    /// keeps; then a furnace and every metal's tools.
    #[test]
    fn a_new_player_can_make_their_first_tools() {
        use crate::mining::hit_rule;
        let content = Content::load(MODS_DIR);
        let planet = content.planet().unwrap();
        let biomes = &planet.biomes.as_ref().unwrap().list;
        // What the land's made of, and what's on and in it.
        let mut land = vec![planet.ground.top, planet.ground.soil, planet.ground.rock];
        let covers = planet
            .covers
            .iter()
            .chain(biomes.iter().flat_map(|b| &b.features.covers))
            .filter(|cover| cover.per_thousand > 0);
        land.extend(covers.flat_map(|cover| cover.blocks.clone()));
        land.extend(
            planet
                .veins
                .iter()
                .chain(biomes.iter().flat_map(|b| &b.features.veins))
                .map(|veins| veins.vein.block),
        );
        if let Some(strata) = &planet.strata {
            let natural = land.clone();
            for (_, table) in &strata.materials {
                land.extend(natural.iter().map(|b| table[b.0 as usize]));
            }
            land.sort_unstable_by_key(|b| b.0);
            land.dedup();
        }
        let trees = biomes.iter().flat_map(|biome| &biome.features.trees);
        for grow in trees.flat_map(|trees| &trees.grow) {
            land.extend([grow.tree.log, grow.tree.leaves]);
        }
        let recipes = |tag: &str| content.recipes_of(&[tag.to_owned()]).collect::<Vec<_>>();
        let furnace = content.default_item("defaria:furnace").unwrap();
        let mut have = std::collections::BTreeSet::new();
        let mut smelting = false;
        loop {
            let before = have.len();
            // Bare hands, and one of each kind of thing they have.
            let held: Vec<_> = std::iter::once(None)
                .chain(have.iter().copied().map(Some))
                .collect();
            for &block in &land {
                for &held in &held {
                    if hit_rule(&content, block, held).is_ok() {
                        have.extend(could_give(&content, block, held));
                    }
                }
            }
            for recipe in (recipes("hand").into_iter())
                .chain(recipes("smelting").into_iter().filter(|_| smelting))
                .filter(|recipe| recipe.repair.is_none())
            {
                let has = |input: &RecipeInput| match input {
                    RecipeInput::Item { items, .. } => items.iter().any(|i| have.contains(i)),
                    _ => true,
                };
                if recipe.inputs.iter().all(has) {
                    have.extend(recipe.item_outputs().map(|output| output.item));
                }
            }
            if have.len() > before {
                continue;
            }
            if smelting {
                break;
            }
            // All there is without a furnace.
            for id in ["torch", "bedroll", "furnace"] {
                let item = content.default_item(&format!("defaria:{id}")).unwrap();
                assert!(have.contains(&item), "no {id}");
            }
            smelting = have.contains(&furnace);
        }
        for kind in ["pickaxe", "axe", "shovel"] {
            for head in [
                "greystone",
                "ivrel",
                "roskar",
                "duskrock",
                "luma",
                "brindle",
                "veyrite",
            ] {
                let id = format!("defaria:{kind}");
                let head = format!("defaria:{head}");
                let tool = content
                    .item(&id)
                    .unwrap()
                    .state(&[("head", &head)])
                    .unwrap();
                assert!(have.contains(&tool), "no {head} {kind}");
            }
        }
    }

    pub(super) fn base_woods(content: &Content) -> impl Iterator<Item = &str> {
        content
            .materials
            .values()
            .filter(|material| material.tags.iter().any(|tag| tag == "wood"))
            .map(|material| material.id.as_str())
    }

    #[test]
    fn a_log_and_plain_rock_reveal_only_the_starter_line() {
        use crate::{
            crafting::plan_known,
            recipe_knowledge::{Known, known_recipes},
        };
        let content = Content::load(MODS_DIR);
        let stone = content.default_item("defaria:stone").unwrap();
        let smooth = content.default_item("defaria:smooth_stone").unwrap();
        for wood in base_woods(&content) {
            let item = |id| content.item(id).unwrap().state(&[("wood", wood)]).unwrap();
            let log = item("defaria:log");
            let planks = item("defaria:planks");
            let known = known_recipes(&content, &[log, stone].into(), &Default::default());
            for id in &known {
                let recipe = content.recipe(id).unwrap();
                assert!(
                    !matches!(
                        recipe.template(),
                        "defaria:crate"
                            | "defaria:tube"
                            | "defaria:machine_casing"
                            | "defaria:press"
                            | "defaria:combustion_generator"
                            | "defaria:thruster"
                    ),
                    "{id}"
                );
            }
            let craft = |name, have| {
                let id = format!("defaria:{name}[wood={wood}]");
                let recipe = content.recipe(&id).unwrap();
                plan_known(&content, &have, recipe, 1, Known::Only(&known))
            };
            // One log's three planks cover both. The tube needs a real firing.
            let bin = craft("batch_bin", [(planks, 2), (stone, 1)].into());
            assert_eq!(bin.units, 1);
            assert_eq!(bin.steps[0].outputs, [(item("defaria:batch_bin"), 1)]);
            assert_eq!(
                craft("wooden_tube", [(planks, 1), (stone, 1)].into()).units,
                0
            );
            let tube = craft("wooden_tube", [(planks, 1), (smooth, 1)].into());
            assert_eq!(tube.units, 1);
            let frame = content
                .item("defaria:tube")
                .unwrap()
                .state(&[("frame", wood)])
                .unwrap();
            assert_eq!(tube.steps[0].outputs, [(frame, 1)]);
            let block = content.item_state(frame).unwrap().block.unwrap();
            let conduit = content.conduit(block).unwrap();
            assert_eq!(conduit.throughput, 2.);
        }
    }

    /// Leaves are kept only when cut with an axe in hand, a chainsaw being
    /// one: neither by hand or with another tool, nor when a felled tree's
    /// crown falls (nothing in hand).
    #[test]
    fn leaves_are_kept_only_with_an_axe() {
        let content = Content::load(MODS_DIR);
        for wood in base_woods(&content) {
            let leaves = content.block("defaria:leaves").unwrap();
            let state = leaves.state(&[("wood", wood)]).unwrap();
            let own = content.item("defaria:leaves").unwrap();
            let own = own.state(&[("wood", wood)]).unwrap();
            let gives = |held: Option<&str>| {
                let held = held.map(|id| content.default_item(id).unwrap());
                could_give(&content, state, held).contains(&own)
            };
            assert!(gives(Some("defaria:axe")) && gives(Some("defaria:chainsaw")));
            for held in [None, Some("defaria:pickaxe"), Some("defaria:stick")] {
                assert!(!gives(held), "{wood}: {held:?}");
            }
        }
    }

    /// What breaking `block` with `held` in hand gives, now and then or
    /// always.
    fn could_give(content: &Content, block: BlockState, held: Option<ItemState>) -> Vec<ItemState> {
        match &content.state(block).drops {
            Some(drops) => (drops.iter())
                .filter(|drop| drop.comes_with(content, held))
                .map(|drop| drop.output.item)
                .collect(),
            None => (crate::game_mode::item_for_block(content, block).into_iter()).collect(),
        }
    }

    /// A loose stick gives a stick of its own wood, and nothing else.
    #[test]
    fn a_loose_stick_is_a_stick_of_its_wood() {
        let content = Content::load(MODS_DIR);
        for wood in base_woods(&content) {
            let of = [("wood", wood)];
            let loose = content.block("defaria:loose_stick").unwrap();
            let stick = content.item("defaria:stick").unwrap();
            let state = loose.state(&of).unwrap();
            let item = stick.state(&of).unwrap();
            assert_eq!(
                content.item_state(item).unwrap().block,
                Some(state),
                "{wood}"
            );
            assert_eq!(content.roll_drops(state, &mut 0), [(item, 1)], "{wood}");
        }
    }

    /// What lies loose on each biome's own ground is enough for the rock
    /// tools, with no trees or shores near: its sticks as common as the
    /// stones.
    #[test]
    fn every_biomes_loose_bits_make_the_rock_tools() {
        use crate::mining::hit_rule;
        let content = Content::load(MODS_DIR);
        let planet = content.planet().unwrap();
        for (i, biome) in planet.biomes.as_ref().unwrap().list.iter().enumerate() {
            let top = biome.ground.top;
            let mut have = Vec::new();
            for cover in planet.covers.iter().chain(&biome.features.covers) {
                // Rattlebrush also drops sticks, but cannot stand in for local timber.
                if !matches!(
                    content.block_of(cover.blocks[0]).id.as_str(),
                    "defaria:loose_stick" | "defaria:loose_stone"
                ) {
                    continue;
                }
                let lies_here = cover.per_thousand > 0 && cover.on.contains(&top);
                if !lies_here || hit_rule(&content, cover.blocks[0], None).is_err() {
                    continue;
                }
                have.extend(could_give(&content, cover.blocks[0], None));
            }
            let common = |id: &str| {
                let covers = planet.covers.iter().chain(&biome.features.covers);
                let of = covers.filter(|cover| content.block_of(cover.blocks[0]).id == id);
                of.map(|cover| cover.per_thousand).sum::<u64>()
            };
            let stones = common("defaria:loose_stone");
            assert_eq!(common("defaria:loose_stick"), stones, "biome {i}");
            // What recipes whose ids start with `defaria:{of}[` make by hand
            // of what's in `have`.
            let made = |have: &[ItemState], of: &str| -> Vec<ItemState> {
                let id = format!("defaria:{of}[");
                (content.recipes_of(&["hand".to_owned()]))
                    .filter(|recipe| recipe.id.starts_with(&id))
                    .filter(|recipe| {
                        recipe.inputs.iter().all(|input| match input {
                            RecipeInput::Item { items, .. } => {
                                items.iter().any(|item| have.contains(item))
                            }
                            _ => false,
                        })
                    })
                    .flat_map(|recipe| recipe.item_outputs().map(|output| output.item))
                    .collect()
            };
            for tool in ["pickaxe", "axe", "shovel"] {
                let heads = made(&have, &format!("rock_{tool}_head"));
                assert!(made(&have, tool).is_empty(), "it takes a head");
                let with_heads = [have.clone(), heads].concat();
                let makes = !made(&with_heads, tool).is_empty();
                assert!(makes, "no rock {tool} from the ground of biome {i}");
            }
        }
    }

    #[test]
    fn shovel_upgrades_reduce_hits_on_dirt_and_turf() {
        use crate::mining::{FULL_DAMAGE, damage_share, hit_rule};

        let content = Content::load(MODS_DIR);
        let shovel = content.item("defaria:shovel").unwrap();
        let soil = content.block("defaria:soil").unwrap();
        for turf in [
            "none",
            "defaria:fern_grass",
            "defaria:mint_grass",
            "defaria:ochre",
        ] {
            let dirt = soil
                .state(&[("soil", "defaria:dirt"), ("turf", turf)])
                .unwrap();
            let hits = |head| {
                let item = shovel.state(&[("head", head)]).unwrap();
                let damage = hit_rule(&content, dirt, Some(item)).unwrap();
                FULL_DAMAGE.div_ceil(damage_share(damage, content.state(dirt).hardness))
            };
            assert_eq!(hits("defaria:greystone"), 4, "{turf}");
            assert_eq!(hits("defaria:luma"), 2, "{turf}");
            assert_eq!(hits("defaria:brindle"), 3, "{turf}");
        }
    }

    /// Every block of the base game needs the tool its material says: wood
    /// an axe, soil a shovel, rock, ore and metal a pickaxe, and what's cut
    /// from one the same. Only what's weak, listed here, breaks by hand.
    #[test]
    fn the_base_games_blocks_need_their_tools() {
        let content = Content::load(MODS_DIR);
        let ids = |ids: &'static str| ids.split_whitespace().collect::<Vec<_>>();
        let axe = ids("log planks crate batch_bin");
        let hand = ids(
            "crop_honeybell crop_duskbell crop_cinderbloom crop_stillbloom crop_silverreed crop_ribbon_grass \
             leaves ribbon_grass rattlebrush loose_stone loose_stick foldleaf duskbell pinlight \
             cinderbloom honeybell marshcap silverreed stillbloom raftleaf milkcap sapling glass \
             stained_glass thatch torch bedroll lamp powered_lamp wool \
             wick_tip velvet_moss wick_lantern light_tile laid_item bellows glass_threads ringcap lamproot acidcap oilcap crystal_bud",
        );
        let mut seen = 0;
        for block in &content.blocks {
            let Some(id) = block.id.strip_prefix("defaria:") else {
                continue;
            };
            // What it's cut from: `slab(defaria:planks)`.
            let whole = (id.split_once('(')).map_or(id, |(_, of)| of.trim_end_matches(')'));
            let whole = whole.strip_prefix("defaria:").unwrap_or(whole);
            // Fluids aren't mined.
            if content.state(BlockState(block.first_state)).fluid.is_some() {
                continue;
            }
            let needs = match whole {
                "gravestone" => continue,
                "soil" | "colored_sand" | "growing_bed" | "gravel" | "silt_cracks" => {
                    Some("shovel")
                }
                _ if axe.contains(&whole) => Some("axe"),
                _ if hand.contains(&whole) => None,
                _ => Some("pickaxe"),
            };
            for state in block.first_state..block.first_state + block.state_count {
                let state = content.state(BlockState(state));
                let kind = state.tool.as_ref().map(|tool| tool.kind.as_str());
                let needs = if whole == "tube"
                    && state.values.iter().any(|(key, value)| {
                        key == "frame" && content.materials[value].has_tag("wood")
                    }) {
                    Some("axe")
                } else {
                    needs
                };
                assert_eq!(kind, needs, "{id} {:?}", state.values);
                seen += 1;
            }
        }
        assert!(seen > 100, "{seen}");
    }

    /// The base game's sky agrees with its star: day while it's well up,
    /// no stars while it's up at all, night once it's well down, and in
    /// between the sky and its light darker the lower it is, so the
    /// ground darkens as it sets. Night is dark, but not black.
    #[test]
    fn the_home_sky_darkens_as_its_star_sets() {
        let content = Content::load(MODS_DIR);
        let sky = &content.planet().unwrap().sky;
        let day = sky.day.unwrap() as f64;
        let elevation = |time: f64| sky.star_direction(time * day).y.asin().to_degrees();
        let luminance = |color: Color| {
            let c = color.to_linear();
            0.2126 * c.red + 0.7152 * c.green + 0.0722 * c.blue
        };
        let night = sky.daylight(0.0);
        assert!((0.04..0.12).contains(&night), "night's light {night}");
        let steps = 2000;
        for i in 0..=steps {
            let time = i as f64 / steps as f64;
            let up = elevation(time);
            if up > 17.0 {
                assert_eq!(sky.daylight(time), 1.0, "at {time}, {up} degrees up");
            }
            if up > 0.0 {
                assert_eq!(sky.starlight(time), 0.0, "stars at {time}, {up} degrees up");
            } else {
                // Gone, and the ground with it, well short of day.
                assert!(sky.daylight(time) <= 0.35, "lit at {time}, {up} degrees");
            }
            if sky.starlight(time) > 0.0 {
                assert!(
                    sky.daylight(time) <= 2.5 * night,
                    "lit under the stars at {time}"
                );
            }
            if up < -14.0 {
                assert!(
                    sky.daylight(time) <= night + 1e-4,
                    "lit at {time}, {up} degrees"
                );
                assert_eq!(sky.starlight(time), 1.0, "no night sky at {time}");
            }
        }
        // Lower, darker: through the evening, and the morning backwards.
        // The light all the way; the sky once the star has gone.
        for (from, to) in [(0.5, 1.0), (0.5, 0.0)] {
            let at = |i: usize| from + (to - from) * i as f64 / steps as f64;
            for i in 0..steps {
                let (a, b) = (at(i), at(i + 1));
                assert!(sky.daylight(b) <= sky.daylight(a) + 1e-4, "light at {b}");
                // The sky glows at sunset, but darkens once it's gone.
                if elevation(a) < 0.0 {
                    assert!(
                        luminance(sky.at(b).color) <= luminance(sky.at(a).color) + 1e-3,
                        "sky at {b}"
                    );
                }
            }
        }
    }

    /// The test mods load with no errors and have what the tests expect.
    #[test]
    fn the_fixture_loads_cleanly() {
        let content = fixture();
        assert_eq!(content.mods[0].id, "fixture");
        assert_eq!(content.blocks[0].id, AIR);
        assert!(BlockState::AIR.is_air());
        assert!(content.state(BlockState::AIR).faces.is_empty());
        for name in ["stone", "soil", "log", "planks"] {
            let id = format!("fixture:{name}");
            let state = content.default_state(&id).unwrap();
            assert_eq!(content.state(state).faces.len(), 6, "{id}");
            // Every block gets an item that places it.
            assert_eq!(
                content.default_item_info(&id).unwrap().block,
                Some(state),
                "{id}"
            );
        }
        let pickaxe = content.default_item_info("fixture:pickaxe").unwrap();
        assert_eq!(pickaxe.block, None);
        assert_eq!(pickaxe.name, "Iron Pickaxe");
        assert!(content.item("fixture:pickaxe").unwrap().unique);
        assert!(!content.item("fixture:stone").unwrap().unique);
        assert_eq!(
            pickaxe.texture,
            content.texture("fixture:pickaxe(handle=fixture:oak,head=fixture:iron)")
        );
    }

    /// The base game's drill does a pickaxe's and a shovel's work: faster
    /// than its bit's pickaxe cold, faster still hot, and lasting longer. Every
    /// pair of metals can be made.
    #[test]
    fn the_base_games_drill() {
        let content = Content::load(MODS_DIR);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let item = |id: &str, values: &[(&str, &str)]| {
            let item = content.item(id).unwrap().state(values).unwrap();
            (item, content.tool(item).unwrap())
        };
        let metals: Vec<&str> = (content.materials.iter())
            .filter(|(_, material)| material.has_tag("metal"))
            .map(|(id, _)| id.as_str())
            .collect();
        assert!(metals.len() >= 3);
        let stone = content.state(content.default_state("defaria:stone").unwrap());
        for &bit in &metals {
            let (_, pickaxe) = item("defaria:pickaxe", &[("head", bit)]);
            for &body in &metals {
                let (state, drill) = item("defaria:drill", &[("bit", bit), ("body", body)]);
                assert!(drill.is("pickaxe") && drill.is("shovel") && !drill.is("axe"));
                assert_eq!(drill.level, pickaxe.level);
                // Powered drilling doubles its pickaxe's speed even when cold.
                let heat = drill.heat.unwrap();
                let speed = drill.damage / drill.interval / (pickaxe.damage / pickaxe.interval);
                assert!((speed - 2.).abs() < 1e-5, "{bit}: {speed}");
                assert!((speed * heat.speed - 3.8).abs() < 1e-5, "{bit}: {speed}");
                // Seconds from cold to overheated.
                let hot = 1.0 / heat.heating;
                assert!((3.0..10.0).contains(&hot), "{body}: {hot}");
                // It outlasts the pickaxe, on stone.
                let hits = |tool: &ToolStats| (stone.hardness / tool.damage).ceil();
                let of_drill = drill.wear as f32 * stone.hardness / drill.damage;
                let of_pickaxe = pickaxe.wear as f32 * hits(&pickaxe);
                assert!(of_drill < of_pickaxe, "{bit}: {of_drill} {of_pickaxe}");
                // It's made by hand, and mended with its bit's metal.
                let made = (content.recipes.iter())
                    .any(|recipe| recipe.item_outputs().any(|out| out.item == state));
                assert!(made, "{bit} {body}");
            }
        }
    }

    /// Pickaxes, axes, shovels and knives take a rock head as well as a
    /// metal one, drawn as knapped stone; swords and wrenches stay metal.
    /// Sticks come in every wood. Names, hardness and weight come from the
    /// materials.
    #[test]
    fn tools_take_rock_heads_and_sticks_any_wood() {
        let content = fixture();
        let info = |item: &str, values: &[(&str, &str)]| {
            let item = content.item(item).unwrap();
            content.item_state(item.state(values).unwrap()).unwrap()
        };
        for tool in ["pickaxe", "axe", "shovel", "knife"] {
            let id = format!("fixture:{tool}");
            let granite = info(
                &id,
                &[("head", "fixture:granite"), ("handle", "fixture:birch")],
            );
            assert_eq!(
                granite.texture,
                content.texture(&format!(
                    "fixture:{tool}_rock(handle=fixture:birch,head=fixture:granite)"
                )),
                "{tool}"
            );
            assert!(granite.name.starts_with("Granite "), "{}", granite.name);
            let iron = info(&id, &[("head", "fixture:iron")]);
            assert_eq!(
                iron.texture,
                content.texture(&format!(
                    "fixture:{tool}(handle=fixture:oak,head=fixture:iron)"
                )),
                "{tool}"
            );
            // Metal or rock heads, by wood handles.
            let item = content.item(&id).unwrap();
            let count = |tag: &str| {
                content
                    .materials
                    .values()
                    .filter(|m| m.has_tag(tag))
                    .count()
            };
            assert_eq!(
                item.state_count as usize,
                (count("metal") + count("rock")) * count("wood"),
                "{tool}"
            );
        }
        let pickaxe = info(
            "fixture:pickaxe",
            &[("head", "fixture:granite"), ("handle", "fixture:oak")],
        );
        assert_eq!(pickaxe.name, "Granite Pickaxe");
        // Stone is softer and lighter than iron, so a stone pickaxe is
        // softer and lighter than an iron one.
        let stone = info("fixture:pickaxe", &[("head", "fixture:stone")]);
        let iron = info("fixture:pickaxe", &[("head", "fixture:iron")]);
        assert_eq!(stone.hardness, (3.0 * 1.5 + 1.0) / 4.0);
        assert!(stone.weight < iron.weight);
        assert!(
            content
                .item("fixture:sword")
                .unwrap()
                .state(&[("head", "fixture:stone")])
                .is_none()
        );

        let stick = info("fixture:stick", &[("wood", "fixture:spruce")]);
        assert_eq!(stick.name, "Spruce Stick");
        assert_eq!(
            stick.texture,
            content.texture("fixture:stick(wood=fixture:spruce)")
        );
        assert!(!content.item("fixture:stick").unwrap().unique);
    }

    #[test]
    fn states_count_properties_last_fastest() {
        let content = fixture();
        let log = content.block("fixture:log").unwrap();
        // Three axes by three woods; `wood` comes after `axis`, so it
        // counts fastest.
        assert_eq!(log.state_count, 9);
        assert_eq!(log.state(&[]), Some(log.default_state()));
        let x = log.state(&[("axis", "x")]).unwrap();
        assert_eq!(x.0, log.first_state + 3);
        let birch = log
            .state(&[("axis", "x"), ("wood", "fixture:birch")])
            .unwrap();
        assert_eq!(birch.0, x.0 + 1);
        assert_eq!(content.block_of(x).id, "fixture:log");
        assert_eq!(
            content.state(x).values,
            [
                ("axis".into(), "x".into()),
                ("wood".into(), "fixture:oak".into())
            ]
        );
        assert_eq!(content.state(birch).name, "Birch Log");
        assert_eq!(log.state(&[("axis", "w")]), None);
        assert_eq!(log.state(&[("colour", "x")]), None);
    }

    #[test]
    fn unknown_states_read_as_air() {
        let content = fixture();
        let state = content.state(BlockState(u16::MAX));
        assert!(state.faces.is_empty());
        assert_eq!(content.block_of(BlockState(u16::MAX)).id, AIR);
    }

    /// Soil is every soil material with or without every turf: bare, it's
    /// its own texture all round; with a turf, the turf's on top, hanging
    /// over the soil's sides, and the bottom is bare soil.
    #[test]
    fn soil_is_any_soil_with_or_without_turf() {
        let content = fixture();
        let soil = content.block("fixture:soil").unwrap();
        // The texture on a face, and its images' names.
        let texture = |state: BlockState, normal: Vec3| {
            let face = content
                .state(state)
                .faces
                .iter()
                .find(|f| f.normal == normal);
            let texture = &content.textures[face.unwrap().layer as usize];
            let images: Vec<&str> = texture
                .layers
                .iter()
                .map(|layer| layer.image.rsplit('/').next().unwrap())
                .collect();
            (texture.id.clone(), images.join(" "))
        };
        for (material, name) in [
            ("dirt", "Dirt"),
            ("sand", "Sand"),
            ("gravel", "Gravel"),
            ("loam", "Loam"),
        ] {
            let id = format!("fixture:{material}");
            let image = format!("{material}.png");
            let bare = soil.state(&[("soil", &id)]).unwrap();
            assert_eq!(content.state(bare).name, name);
            let soil_texture = (format!("fixture:soil(soil={id})"), image.clone());
            for normal in [Vec3::Y, Vec3::NEG_Y, Vec3::X] {
                assert_eq!(texture(bare, normal), soil_texture);
            }
            let turfed = soil
                .state(&[("soil", &id), ("turf", "fixture:grass")])
                .unwrap();
            assert_eq!(content.state(turfed).name, format!("{name} with Grass"));
            assert_eq!(
                texture(turfed, Vec3::Y),
                (
                    "fixture:turf(turf=fixture:grass)".into(),
                    "grass.png".into()
                )
            );
            assert_eq!(
                texture(turfed, Vec3::X),
                (
                    format!("fixture:soil_turf(soil={id},turf=fixture:grass)"),
                    format!("{image} grass_side.png")
                )
            );
            assert_eq!(texture(turfed, Vec3::NEG_Y), soil_texture);
            // Each one is its own item.
            let item = content.item("fixture:soil").unwrap();
            for (values, block) in [
                (vec![("soil", id.as_str())], bare),
                (
                    vec![("soil", id.as_str()), ("turf", "fixture:grass")],
                    turfed,
                ),
            ] {
                let state = item.state(&values).unwrap();
                assert_eq!(content.item_state(state).unwrap().block, Some(block));
            }
        }
        assert_eq!(soil.default_state(), block("soil"));
        assert_eq!(content.state(block("soil")).name, "Dirt");
    }

    /// Shale is a rock, so it reaches every block that takes any rock:
    /// bare, with ore in it, and as a slab, on stone's image with its own
    /// colors and numbers.
    #[test]
    fn shale_is_a_rock() {
        let content = fixture();
        let shale = &content.materials["fixture:shale"];
        assert_eq!(shale.name, "Shale");
        assert_eq!(shale.tags, ["rock"]);
        let stone = &content.materials["fixture:stone"];
        assert_ne!(shale.palette, stone.palette);
        let bare = block_with("stone", &[("rock", "fixture:shale")]);
        assert_eq!(content.state(bare).name, "Shale");
        assert_eq!(content.state(bare).hardness, shale.hardness);
        assert_eq!(content.state(bare).weight, shale.weight);
        let ore = block_with(
            "stone",
            &[("rock", "fixture:shale"), ("ore", "fixture:coal")],
        );
        assert_eq!(content.state(ore).name, "Shale Coal Ore");
        // All of the rock's weight and a quarter of the coal's (`sum`).
        let coal = &content.materials["fixture:coal"];
        assert_eq!(content.state(ore).weight, shale.weight + 0.25 * coal.weight);
        let slab = block_with("slab(stone)", &[("rock", "fixture:shale")]);
        assert_eq!(content.state(slab).name, "Shale Slab");
        assert_eq!(content.state(slab).weight, shale.weight / 2.0);
        let face = &content.state(bare).faces[0];
        let texture = &content.textures[face.layer as usize];
        assert_eq!(texture.id, "fixture:stone(rock=fixture:shale)");
        assert!(texture.layers[0].image.ends_with("/stone.png"));
        assert_eq!(texture.layers[0].palette, shale.palette);
    }

    /// Thatch is a building block, whole and as a slab, drawn with the
    /// thatch image in the thatch material's colors.
    #[test]
    fn thatch_is_a_building_block() {
        let content = fixture();
        let thatch = &content.materials["fixture:thatch"];
        for (id, name, weight) in [
            ("thatch", "Thatch", thatch.weight),
            ("slab(thatch)", "Thatch Slab", thatch.weight / 2.0),
        ] {
            let state = content.state(block(id));
            assert_eq!(state.name, name);
            assert_eq!(state.hardness, thatch.hardness, "{id}");
            assert_eq!(state.weight, weight, "{id}");
            let texture = &content.textures[state.faces[0].layer as usize];
            assert_eq!(texture.id, "fixture:thatch");
            assert!(texture.layers[0].image.ends_with("/thatch.png"));
            assert_eq!(texture.layers[0].palette, thatch.palette);
            let item = content.item(&qualify(id, "fixture").unwrap()).unwrap();
            let category = content.item_category(item.default_state()).unwrap();
            assert_eq!(category.id, "fixture:building", "{id}");
        }
    }

    /// Cobblestone, bricks and smooth stone, and a slab of each, come in
    /// every rock: named after it, listed under building, as hard as the
    /// rock and weighing what it does (half for a slab), with the
    /// building's own layer colored by the rock all round.
    #[test]
    fn rock_building_blocks_come_in_every_rock() {
        let content = fixture();
        let rocks: Vec<&Material> = content
            .materials
            .values()
            .filter(|m| m.has_tag("rock"))
            .collect();
        assert!(rocks.len() >= 3, "stone, granite and slate at least");
        // Block, its name, its texture and layer image, and its weight
        // as a share of a whole block of the rock.
        let blocks = [
            ("cobblestone", "Cobbled {}", "cobblestone", 1.0),
            ("slab(cobblestone)", "Cobbled {} Slab", "cobblestone", 0.5),
            ("stone_bricks", "{} Bricks", "stone_bricks", 1.0),
            ("slab(stone_bricks)", "{} Bricks Slab", "stone_bricks", 0.5),
            ("smooth_stone", "Smooth {}", "smooth_stone", 1.0),
            ("slab(smooth_stone)", "Smooth {} Slab", "smooth_stone", 0.5),
        ];
        let shape = |id: &str| &content.state(content.default_state(id).unwrap()).collision;
        // Slabs come in each of their halves too.
        let halves = |id: &str| {
            content
                .block(id)
                .unwrap()
                .properties
                .iter()
                .find(|p| p.name == "half")
                .map_or(1, |p| p.values.len())
        };
        for (name, label, texture_name, share) in blocks {
            // A slab is the shape of a stone slab, the rest a whole block.
            let model = if name.starts_with("slab(") {
                "fixture:slab(fixture:stone)"
            } else {
                "fixture:stone"
            };
            let id = qualify(name, "fixture").unwrap();
            let block = content.block(&id).unwrap();
            assert_eq!(
                block.state_count as usize,
                rocks.len() * halves(&id),
                "{id}"
            );
            for rock in &rocks {
                let state = block.state(&[("rock", &rock.id)]).unwrap();
                let info = content.state(state);
                assert_eq!(info.name, label.replace("{}", &rock.name), "{id}");
                assert_eq!(info.hardness, rock.hardness, "{id} of {}", rock.id);
                assert_eq!(info.weight, rock.weight * share, "{id} of {}", rock.id);
                assert_eq!(&info.collision, shape(model), "{id}");
                assert_eq!(info.faces.len(), 6, "{id}");
                let tile = format!("fixture:{texture_name}(rock={})", rock.id);
                for face in &info.faces {
                    let texture = &content.textures[face.layer as usize];
                    assert_eq!(texture.id, tile);
                    let images: Vec<&str> = texture
                        .layers
                        .iter()
                        .map(|layer| layer.image.rsplit('/').next().unwrap())
                        .collect();
                    assert_eq!(images, [format!("{texture_name}.png")]);
                    assert_eq!(texture.layers[0].palette, rock.palette, "{tile}");
                }
                let item = content.item(&id).unwrap().state(&[("rock", &rock.id)]);
                let item = item.unwrap();
                assert_eq!(content.item_state(item).unwrap().block, Some(state));
                assert_eq!(content.item_category(item).unwrap().id, "fixture:building");
            }
        }
    }

    /// Every image the fixture's textures use is in the image set, once.
    #[test]
    fn image_paths_are_listed_once() {
        let paths = fixture().image_paths();
        assert!(paths.contains(&"test-mods/fixture/images/dirt.png".to_string()));
        // Dirt is under both soil and soil_turf but loads once.
        assert_eq!(paths.iter().filter(|p| p.ends_with("/dirt.png")).count(), 1);
    }

    /// A block a shape made is written `shape(block)`, and either may
    /// leave out its mod.
    #[test]
    fn shaped_ids_qualify_both_their_parts() {
        assert_eq!(qualify("slab(stone)", "a"), Ok("a:slab(a:stone)".into()));
        assert_eq!(
            qualify("b:stairs(c:planks)", "a"),
            Ok("b:stairs(c:planks)".into())
        );
        assert!(qualify("slab(St one)", "a").is_err());
        assert!(qualify("slab(stone", "a").is_err());
    }
}
