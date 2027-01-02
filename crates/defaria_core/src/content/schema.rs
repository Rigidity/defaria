//! The JSON5 file formats, as they're written. `docs/modding.md` documents
//! them for modders; keep the two in step.
//!
//! Every struct denies unknown fields, so a misspelt key is an error rather
//! than silently ignored. References to other definitions are plain strings
//! here; [`super::bake`] resolves them.
//!
//! Every type derives `JsonSchema` too, which is what `cargo
//! content-schema` and the content editor describe the files by
//! ([`super::DefKind::schema`]); doc comments become the schema's
//! descriptions. Types read in several forms by hand (`Forms`) say
//! their schema by hand as well (`schema_forms!`): keep it in step with
//! what they read.
//!
//! A field that names other definitions says which kind with `x-ref` (the
//! kind's folder, `blocks`, or `images` or `scripts`), on itself or the
//! list or map of them; a map whose keys name them says so with
//! `x-ref-keys` (a food's `feeds`). The content editor follows references
//! by these. Mark new ones.

use std::{collections::BTreeMap, fmt, marker::PhantomData};

use bevy::reflect::Reflect;
use schemars::JsonSchema;

use crate::block_entity::Value;

use serde::{
    Deserialize, Deserializer,
    de::{
        self, MapAccess, SeqAccess, Unexpected, Visitor,
        value::{MapAccessDeserializer, SeqAccessDeserializer},
    },
};

/// `mod.json5`, at the root of a mod folder.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The namespace of everything the mod defines: `<id>:<name>`.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    /// Mods that must load first.
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// Which side of a game the mod is for.
    #[serde(default)]
    pub side: ModSide,
    /// The mod's main script, in its `scripts/`: the one that gets the
    /// mod-wide hooks on the server (`on_player_joined`, `on_chat`, ...;
    /// see `docs/scripting.md`).
    #[serde(default)]
    #[schemars(extend("x-ref" = "scripts"))]
    pub main: Option<String>,
}

/// `cracks/<name>.json5`: the images drawn on a block being mined, which
/// a planet picks by id.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CracksDef {
    /// Image ids, from a hairline crack to one about to break.
    #[schemars(extend("x-ref" = "images"))]
    pub images: Vec<String>,
}

/// Which side of a game a mod is for (`side` in `mod.json5`). A server
/// sends its `both` mods to the clients that join it; its `server` mods
/// stay with it, and a client's `client` mods with the client. Neither of
/// those may define anything (`content::load::order` refuses them), so
/// the block and item states both sides number are the `both` mods'.
#[derive(
    Deserialize, JsonSchema, serde::Serialize, Debug, Clone, Copy, PartialEq, Eq, Hash, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum ModSide {
    /// Content and scripts for both sides: sent to every client.
    #[default]
    Both,
    /// Scripts the server alone runs (gameplay or admin): never sent.
    Server,
    /// Scripts a client alone runs, kept on that client and optional.
    Client,
}

impl ModSide {
    /// How it's written in `mod.json5`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Server => "server",
            Self::Client => "client",
        }
    }

    /// Whether a mod for this side may depend on one for `other`: a `both`
    /// mod only on `both` mods (it loads on every side), a `server` or
    /// `client` one on its own side's too.
    pub fn may_depend_on(self, other: ModSide) -> bool {
        other == Self::Both || other == self
    }

    /// Whether the mod's scripts load on `side`.
    pub fn runs_on(self, side: crate::script::Side) -> bool {
        match self {
            Self::Both => true,
            Self::Server => side == crate::script::Side::Server,
            Self::Client => side == crate::script::Side::Client,
        }
    }
}

/// `materials/<name>.json5`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct MaterialDef {
    /// Shown in names that use the material, such as "{wood} Log".
    #[serde(default)]
    pub name: Option<String>,
    /// Tooltip text for items that request it with `{property.description}`.
    #[serde(default)]
    pub description: Option<String>,
    /// Groups the material belongs to, which properties choose from
    /// (`"#wood"`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Two to eight colors, darkest first, spread over the gray levels.
    pub palette: Vec<String>,
    /// Other palettes for particular uses, by role: a layer with
    /// `role: "leaves"` takes the material's `leaves` palette, or its main
    /// one if it has none.
    #[serde(default)]
    pub palettes: BTreeMap<String, Vec<String>>,
    /// Images of its own, by texture (`ore`, `defaria:log_top`): where the
    /// texture is made with this material, the layer the material colors
    /// shows this image instead of the texture's. A texture it isn't given
    /// for shows the texture's own image in the material's palette.
    #[serde(default)]
    #[schemars(extend("x-ref-keys" = "textures"))]
    pub images: BTreeMap<String, LayerImagesDef>,
    /// How hard it is to break, unitless: dirt is about 0.5, stone 1.5.
    pub hardness: f32,
    /// What a whole block of it weighs, on the game's weight scale: earth
    /// 1.5, stone 2, metal 3 or 4 (a player carries 500).
    pub weight: f32,
    /// Other named numbers, such as `conductivity`, which attributes read
    /// as they read `hardness` and `weight`.
    #[serde(default)]
    pub stats: BTreeMap<String, f32>,
    /// What blocks of it sound like, where a block names none of its own.
    #[serde(default)]
    pub sounds: Option<BlockSoundsDef>,
    /// The particles that come off blocks of it, where a block names none
    /// of its own.
    #[serde(default)]
    pub particles: BlockParticlesDef,
    /// The tool that works it, which blocks made mostly of it need to be
    /// mined. Left out, they break by hand.
    #[serde(default)]
    pub tool: Option<MaterialToolDef>,
}

/// A material's own images for one texture: an image, for the one layer the
/// material colors, or an image by layer, for a texture where it colors
/// several. A layer goes by its `role`, or by its input's name without one.
#[derive(Debug, Clone)]
pub enum LayerImagesDef {
    One(String),
    Layers(BTreeMap<String, String>),
}

/// A material's `tool`, what mines the blocks made of it, or a drop's,
/// what it takes to get it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MaterialToolDef {
    /// A kind of tool, as items name theirs: `pickaxe`, `axe`, ...
    pub kind: String,
    /// The least level of tool that works it: a lower one does it no
    /// damage. Apart from its hardness, which is how much work it takes.
    /// Default 0: any tool of the kind.
    #[serde(default)]
    pub level: f32,
}

/// `sounds/<name>.json5`: a sound effect, one of its `files` picked at
/// random each time it plays.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SoundDef {
    /// Its variants: the names of `.ogg` files in the mod's `sounds/`
    /// folder (`"stone_1"` is `sounds/stone_1.ogg`), or another mod's
    /// (`"other:stone_1"`). Empty, or each missing, it plays nothing.
    #[serde(default)]
    pub files: Vec<String>,
    /// How loud, 0 to 1.
    #[serde(default = "full_volume")]
    pub volume: f32,
    /// How much its pitch varies each time, up or down, as a share: 0.1
    /// plays it from 10% lower to 10% higher. 0 to 0.5.
    #[serde(default = "default_pitch")]
    pub pitch: f32,
    /// The least time between one playing and the next, in seconds: any
    /// sooner is left out, so many at once don't pile up into one loud
    /// noise. One much nearer than the last still plays. 0 to 10; left
    /// out, 0: they all play.
    #[serde(default)]
    pub gap: f32,
    /// What the engine plays it for, besides the blocks, materials and
    /// items that name it: clicking a button, picking an item up, and so
    /// on.
    /// If two sounds play for one, the later mod's does.
    #[serde(default)]
    pub plays: Vec<GameSound>,
}

/// Something in the game, not a block's, that makes a sound: a sound's
/// `plays` says which it plays for.
#[derive(
    serde::Serialize,
    Deserialize,
    JsonSchema,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum GameSound {
    /// A button on a screen or menu clicked.
    Click,
    /// A player picking a dropped item up.
    Pickup,
    /// First discovery of a planet or biome.
    Discovery,
    /// A player throwing an item.
    Drop,
    /// A player eating one of a food.
    Eat,
    /// A tool wearing out and breaking in a player's hand.
    ToolBreak,
    /// A player hitting a block that what's in their hand can't damage.
    Blocked,
    /// A tool overheating in a player's hand.
    Overheat,
    /// A player putting something on, or taking it off.
    Wear,
}

fn full_volume() -> f32 {
    1.0
}

fn default_pitch() -> f32 {
    0.1
}

/// What a block sounds like: a sound for each thing that happens to it.
/// `all` is any of them it doesn't name.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BlockSoundsDef {
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub all: Option<String>,
    /// When it's broken.
    #[serde(default, rename = "break")]
    #[schemars(extend("x-ref" = "sounds"))]
    pub broken: Option<String>,
    /// When it's placed.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub place: Option<String>,
    /// Each hit that damages it.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub hit: Option<String>,
    /// Each footstep on it.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub step: Option<String>,
}

/// The particle effects (`particles/`) that come off a block. Each left
/// out is bits coloured by its texture.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BlockParticlesDef {
    /// When it's broken, from its middle.
    #[serde(default, rename = "break")]
    #[schemars(extend("x-ref" = "particles"))]
    pub broken: Option<String>,
    /// Each hit that damages it, off the face that's hit.
    #[serde(default)]
    #[schemars(extend("x-ref" = "particles"))]
    pub hit: Option<String>,
}

/// Particles that come off a block for as long as it's there: a chimney's
/// smoke.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GivesOffDef {
    /// The particle effect (`particles/`).
    #[schemars(extend("x-ref" = "particles"))]
    pub particles: String,
    /// Seconds between one burst of it and the next, 0.05 to 60.
    pub every: f32,
    /// Where it comes off, in blocks from the block's low corner, as in a
    /// model, each -1 to 2. It turns with the block's `rotate`. Default
    /// the middle.
    #[serde(default = "middle")]
    pub at: [f32; 3],
    /// Emit only if the burst centre is in empty air (no block or fluid).
    #[serde(default)]
    pub air_only: bool,
}

fn middle() -> [f32; 3] {
    [0.5; 3]
}

/// What an item sounds like, instead of what plays for every item (a
/// sound's `plays`).
#[derive(Deserialize, JsonSchema, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ItemSoundsDef {
    /// When one is eaten, for `food`. Default the sound that plays `eat`.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub eat: Option<String>,
    /// When it wears out and breaks, for a `tool` with `durability`.
    /// Default the sound that plays `tool_break`.
    #[serde(default, rename = "break")]
    #[schemars(extend("x-ref" = "sounds"))]
    pub broken: Option<String>,
    /// When it overheats, for a `tool` with `heat`. Default the sound that
    /// plays `overheat`.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub overheat: Option<String>,
}

/// `textures/<name>.json5`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct TextureDef {
    /// Foliage shading strength (0 to 1). For standalone cutout cubes.
    /// Mirrors faces, varies canopy tones and thickens distant foliage.
    #[serde(default)]
    pub foliage: f32,
    /// Bottom first.
    pub layers: Vec<LayerDef>,
    /// How it moves: needed when an image is a strip of frames.
    #[serde(default)]
    pub animation: Option<AnimationDef>,
    /// Makes the faces that show it join their neighbours: where a
    /// neighbour in the face's plane shows the same texture on that side
    /// (or is a block `with` matches), the frame between them goes. Its
    /// `layers` are the unconnected look, which item icons show.
    #[serde(default)]
    pub connect: Option<ConnectDef>,
}

/// A texture's `connect`: the four pieces besides its own look that each
/// quarter of a face picks from (see "Connected textures" in
/// `docs/modding.md`), given as `pieces` or made from the texture by its
/// `border`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ConnectDef {
    /// Layers, as the texture's own, whose images are strips of four
    /// 16×16 pieces, top to bottom: joined left and right, joined above
    /// and below, joined on both but not across the corner, and joined
    /// all round. A layer of one 16×16 image is the same in all four.
    #[serde(default)]
    pub pieces: Option<Vec<LayerDef>>,
    /// The width in pixels, 1 to 7, of the frame round the texture's
    /// edge: the pieces are made from the texture itself, its frame
    /// covered by the pixels inside it where faces join.
    #[serde(default)]
    pub border: Option<u32>,
    /// Blocks its faces join besides those showing the same texture on
    /// that side: `"#glass"` joins every glass.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub with: Option<MatcherDef>,
}

/// A texture's `animation`.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct AnimationDef {
    /// Seconds each frame shows for. Needed when an image has frames.
    #[serde(default)]
    pub frame_time: Option<f32>,
    /// Whether each frame fades into the next, for smooth slow motion.
    #[serde(default)]
    pub blend: bool,
    /// How fast it scrolls along a flowing fluid's faces, in blocks a
    /// second.
    #[serde(default)]
    pub scroll: f32,
    /// Pulse the brightness of the top rows of the texture on a block.
    #[serde(default)]
    pub flicker: Option<FlickerDef>,
}

/// Animated emission from a band of texels. Does not change world lighting.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FlickerDef {
    /// How many rows of pixels glow, counting from the top of the tile (1 to 16).
    pub rows: u32,
    /// Maximum added brightness as a multiple of the texture, 0 to 4.
    pub glow: f32,
    /// Main oscillations per second, above 0 and up to 10.
    pub rate: f32,
}

/// One grayscale image and what colors it: a material, or a palette given
/// right here. A material written `$name` is one of the texture's inputs,
/// which whoever uses the texture fills in.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct LayerDef {
    #[schemars(extend("x-ref" = "images"))]
    pub image: String,
    /// A material, a `$name` input, or `#tag`s: an input named after the
    /// first, taking materials with any of them.
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub material: Option<OneOrMany>,
    /// Which of the material's `palettes` to use, falling back to its main
    /// one.
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub palette: Option<Vec<String>>,
}

/// A texture as blocks and items name it: its id, or its id with materials
/// for its `$inputs`.
#[derive(Debug, Clone)]
pub enum TextureRef {
    Id(String),
    Bound(BoundTexture),
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BoundTexture {
    #[schemars(extend("x-ref" = "textures"))]
    pub texture: String,
    /// Input name to material. `{property}` works here as in the id.
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub materials: BTreeMap<String, String>,
}

/// A block or item property: a list of values, or the materials it can be.
/// Its default is `default`, or else its first value.
#[derive(Debug, Clone)]
pub enum PropertyDef {
    Values(Vec<String>),
    Full(Box<PropertySpec>),
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PropertySpec {
    /// What it's called in tooltips (`Head: Iron`). Left out, its name in
    /// title case.
    #[serde(default)]
    pub name: Option<String>,
    /// Plain values, as in the short form.
    #[serde(default)]
    pub values: Option<Vec<String>>,
    /// Materials, each a material or `#tag` for every material with that
    /// tag, in order of id. A material listed again is skipped.
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub materials: Option<OneOrMany>,
    /// Fluids, each a fluid (a block with `fluid`) or `#tag` for every fluid
    /// with that tag (that has a material of the same id, to color it by),
    /// in order of id: for a machine's `gauge` to show what its tank
    /// holds. Only for blocks, and never part of the item.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub fluids: Option<OneOrMany>,
    /// Adds the value `none` before the materials.
    #[serde(default)]
    pub optional: bool,
    /// The value the block or item has unless something sets it: one of
    /// `values`, a material (or `none`) or a fluid. Left out, it's the
    /// first value, or `none` for an optional material.
    #[serde(default)]
    pub default: Option<String>,
    /// Whether the property is part of the block's item, so each of its
    /// values is a different item. On by default for materials, off for
    /// plain values. Only for blocks.
    #[serde(default)]
    pub item: Option<bool>,
    /// How a placed block picks the value, from where you click or look.
    /// Only for plain block properties.
    #[serde(default)]
    pub place: Option<PlaceDef>,
    /// What the block connects to its neighbours by: a rule's name, or
    /// `true` for a conduit, which connects by its network kind and group.
    /// The property becomes six: `north`, `south`, `east`, `west`, `up` and
    /// `down`, each `"false"` or `"true"`, set by the engine to whether the
    /// neighbour on that side accepts it. Nothing else goes with it. Only
    /// for blocks, once per block.
    #[serde(default)]
    pub connections: Option<ConnectionsDef>,
    /// A stair's corners: the property's values are `straight`,
    /// `inner_left`, `inner_right`, `outer_left` and `outer_right`, set by
    /// the engine from the blocks around: a stair with another across its
    /// back or front turns to meet it. Nothing else goes with it. Only for
    /// blocks, once per block.
    #[serde(default)]
    pub corners: Option<CornersDef>,
    /// Whether the shapes made from the block keep the property: off for
    /// one that means nothing in a slab or stairs (a rock's ore). On by
    /// default. Only for blocks.
    #[serde(default)]
    pub shaped: Option<bool>,
}

/// What a `corners` property turns corners by.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CornersDef {
    /// A rule's name, like an id: blocks with the same rule turn corners
    /// together.
    pub rule: String,
    /// The block's property naming the way it faces: `north`, `south`,
    /// `east` or `west`, the side its tall back is on.
    pub facing: String,
    /// The block's property for which half of its voxel it's in, if it
    /// has one: blocks turn corners only with those in the same half.
    #[serde(default)]
    pub half: Option<String>,
}

/// What a `connections` property connects by.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectionsDef {
    /// A rule, by name: blocks with the same rule join.
    Rule(String),
    /// `true`: the block's `conduit` says, by its network kind and group.
    Conduit,
}

/// How a property is set when the block is placed: `"face"` or `"look"`,
/// or `{ from, values }` to say which value each direction gives.
#[derive(Debug, Clone)]
pub struct PlaceDef {
    pub from: PlaceFrom,
    /// Direction to value. Left out, each direction gives the value named
    /// after its axis (`x`, `y`, `z`) or after itself (`up`, `north`, ...).
    pub values: Option<BTreeMap<Direction, String>>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct PlaceSpec {
    from: PlaceFrom,
    #[serde(default)]
    values: Option<BTreeMap<Direction, String>>,
}

/// Where a placed block's direction comes from.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PlaceFrom {
    /// The side of the block you click: placing on top of a block is `up`.
    Face,
    /// The way you look, along its strongest axis: looking down is `down`.
    Look,
    /// The side of the placed block's voxel nearest where you click: the
    /// side that touches the block clicked, unless the property has no
    /// value for it, when it's the nearest of the others. A slab placed
    /// on the upper half of a block's side is `up`; a vertical slab on a
    /// floor, the side of its voxel the click is toward. Sides equally
    /// near go to the way you look.
    Nearest,
}

/// What a variant's `when` asks of one property: a value, any of several,
/// or none of them. A value may be `#tag`, matching every material (or
/// fluid) with that tag.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Is(OneOrMany),
    Not(NotCondition),
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NotCondition {
    pub not: OneOrMany,
}

/// `models/<name>.json5`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ModelDef {
    /// Texture slots, each with the slot it falls back to (or `null`).
    #[serde(default)]
    pub slots: BTreeMap<String, Option<String>>,
    /// Sides of the block the model covers completely.
    #[serde(default)]
    pub occludes: Vec<Direction>,
    /// The boxes things bump into, within the block. Left out, it's the box
    /// around every face; `[]` is a block you walk through.
    #[serde(default)]
    pub collision: Option<Vec<BoxDef>>,
    /// The boxes the crosshair picks, within the block: smaller than the
    /// block for a plant, so you can aim past it. Left out, its
    /// `collision`, or the whole block if that's `[]` unless the block
    /// is a `surface_detail`.
    #[serde(default)]
    pub target: Option<Vec<BoxDef>>,
    /// Hand-made faces. A model gives these or `boxes`.
    #[serde(default)]
    pub faces: Vec<FaceDef>,
    /// Boxes, whose faces the engine makes: each side's, but where
    /// another box covers it, textured as a full block's face would be
    /// there, and made again after the model turns. A model gives these
    /// or `faces`.
    #[serde(default)]
    pub boxes: Option<Vec<BoxDef>>,
}

/// A box inside a block, from one corner to the opposite one.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct BoxDef {
    pub from: [f32; 3],
    pub to: [f32; 3],
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct FaceDef {
    /// The slot whose texture the face shows.
    pub texture: String,
    /// Hidden when the neighbour on this side covers its facing side.
    #[serde(default)]
    pub cull: Option<Direction>,
    /// Three or four, counter-clockwise seen from the front.
    pub vertices: Vec<VertexDef>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct VertexDef {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
}

/// A side of a block. Up is +Y, south is +Z and east is +X.
#[derive(
    serde::Serialize,
    Deserialize,
    JsonSchema,
    Reflect,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Up,
    Down,
    North,
    South,
    East,
    West,
}

/// `blocks/<name>.json5`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BlockDef {
    /// `{property}` is replaced by its value, or its material's name.
    #[serde(default)]
    pub name: Option<String>,
    /// What it's for, shown in its item's tooltip under the name, with
    /// `{property}` for the item property's name or `{property.description}` for its material's tooltip.
    #[serde(default)]
    pub description: Option<String>,
    /// Each property's values and default.
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyDef>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "models"))]
    pub model: Option<String>,
    /// Slot to texture. Variants merge into this rather than replace it.
    #[serde(default)]
    pub textures: BTreeMap<String, TextureRef>,
    /// Degrees about X, then Y, then Z; multiples of 90.
    #[serde(default)]
    pub rotate: Option<[i32; 3]>,
    /// The light the block gives off: red, green and blue levels, 0 to 15.
    #[serde(default)]
    pub light: Option<[u8; 3]>,
    /// Stretch the last seven levels of this light over twice the distance.
    /// Visual only. Off by default. Also inherited when held.
    #[serde(default)]
    pub extended_light: Option<bool>,
    /// Which of its faces glow, by their texture slot, and how brightly
    /// each is drawn at least, however dark it is: a light level, 0 to 15.
    /// The others are lit as any block's are. Left out, a block that gives
    /// off light is drawn fully lit all over.
    #[serde(default)]
    pub glows: Option<BTreeMap<String, u8>>,
    /// How many levels light loses passing into the block, on top of the
    /// level per block it always loses: 0 to 15. Left out, 0.
    #[serde(default)]
    pub light_filter: u8,
    /// How its faces are drawn: opaque (the default), cut out or
    /// translucent.
    #[serde(default)]
    pub render: Option<Render>,
    /// A fluid: nothing bumps into it, and the crosshair passes through it.
    /// A voxel holds it beside its block, and a block placed into it keeps
    /// as much as its `fluid_room`. It flows, and the player swims in it,
    /// as this says. It has no `model`: it's drawn as a box as high as it's
    /// full.
    #[serde(default)]
    pub fluid: Option<FluidDef>,
    /// How much fluid can share a voxel with the block, in blocks, from 0
    /// to 1: half for a slab, all of it for a plant. A block
    /// placed into fluid keeps that much of it, and fluid flows into the
    /// room it leaves. Left out, 0: it fills its voxel.
    #[serde(default)]
    pub fluid_room: Option<f32>,
    /// Placing a block replaces it, as it would air or a fluid: a block
    /// placed against it goes into its voxel instead of beside it, and
    /// one placed beside something can go where it stands. For plants.
    #[serde(default)]
    pub replaceable: bool,
    /// A decorative mark on its support. The crosshair and drills pass
    /// through it and a ship may land over it. Needs `replaceable: true`,
    /// `item: false`, full fluid room and no collision, targets, neighbour
    /// parts, drops, script or block entity.
    #[serde(default)]
    pub surface_detail: bool,
    /// Its faces show from behind as well as in front.
    #[serde(default)]
    pub double_sided: bool,
    /// How hard each state is to break. Left out, 0.
    #[serde(default)]
    pub hardness: Option<Attribute>,
    /// What each state weighs, on the game's weight scale (stone 2 a
    /// block). Left out, 0.
    #[serde(default)]
    pub weight: Option<Attribute>,
    /// Named numbers for each state, for systems and scripts to read.
    #[serde(default)]
    pub stats: BTreeMap<String, Attribute>,
    /// Applied in order on top of the block's own look, each where its
    /// `when` matches the state.
    #[serde(default)]
    pub variants: Vec<VariantDef>,
    /// Models added to the state's own, each where its `when` matches the
    /// state (or always, without one): a pipe's core, and an arm for each
    /// side it joins.
    #[serde(default)]
    pub parts: Vec<PartDef>,
    /// Whether the block gets an item that places it. On by default.
    #[serde(default = "default_true")]
    pub item: bool,
    /// The category its item is listed under in the inventory.
    #[serde(default)]
    #[schemars(extend("x-ref" = "categories"))]
    pub category: Option<String>,
    /// It's part of a network: a wire, pipe or tube.
    #[serde(default)]
    pub conduit: Option<ConduitDef>,
    /// Each voxel of the block keeps data of its own, beyond its state,
    /// saved with its chunk.
    #[serde(default)]
    pub block_entity: Option<BlockEntityDef>,
    /// It's a machine: its ports onto networks, its energy buffer, tanks
    /// and item slots. A machine has a block entity, which keeps them.
    #[serde(default)]
    pub machine: Option<MachineDef>,
    /// It keeps the chunks around it loaded and running, with nobody near:
    /// a chunk loader. It has a block entity, and the world remembers
    /// where it is, so its chunks load when the world starts.
    #[serde(default)]
    pub loads_chunks: Option<LoadsChunksDef>,
    /// It's a gravestone: a planet that names it in its `grave` puts one
    /// where a survival player dies, holding everything they carried,
    /// until someone takes it all back. It has a block entity, which keeps
    /// the items, and must be `mineable: false`, as mining it would lose
    /// them.
    #[serde(default)]
    pub grave: bool,
    /// It's an item lying where a player put it down: players whose `lays`
    /// names it put it there, holding the item they had in hand (Shift and
    /// right click), which is drawn lying flat at the bottom of its voxel,
    /// a pixel thick, over the block's own look. Breaking it gives that
    /// very item, whatever `drops` gives too, and it's left lying there as
    /// a dropped item if the block goes another way. It has a block entity,
    /// which keeps the item, and must be `item: false`, as laying an item
    /// is what places it.
    #[serde(default)]
    pub laid_item: bool,
    /// Whether players can mine it. False for one nobody can, whatever's in
    /// their hand, in creative too: only a script, a server command or the
    /// block itself takes it away. Default true.
    #[serde(default = "default_true")]
    pub mineable: bool,
    /// How much of a fall's damage landing on it does: 0 for one that
    /// breaks any fall, 0.5 for half, 2 for twice. Landing on several, the
    /// softest counts. It's for blocks to stand on: one with no collision,
    /// or a fluid, does nothing (a fluid breaks falls as the player's
    /// `fall.fluid` says). Default 1.
    #[serde(default = "default_one")]
    pub fall_damage: f32,
    /// Using it (right click, without Shift) makes it the player's respawn
    /// point: they come back on top of it when they die, while it stands.
    /// A bed.
    #[serde(default)]
    pub respawn: bool,
    /// It does a job on a ship: its seat, a thruster or life support. Any
    /// block can be part of a ship, and any tank can hold its fuel; this is
    /// for what does more.
    #[serde(default)]
    pub ship: Option<ShipPartDef>,
    /// It's a launch pad: a rectangle of it, level, is one pad, and a ship
    /// is built in the space above it. A block with `launch_control` beside
    /// it shows what the ship adds up to.
    #[serde(default)]
    pub launch_pad: Option<LaunchPadDef>,
    /// Using it (right click, without Shift) shows what the ship on the
    /// launch pad it touches, corners too, adds up to. It's never part of a
    /// ship.
    #[serde(default)]
    pub launch_control: bool,
    /// What it does to a survival player in it or touching it: a fluid
    /// they're in, a block they stand on or press against. Lava burns.
    #[serde(default)]
    pub contact: Option<ContactDef>,
    /// The script whose hooks run for it (`on_use`, `on_placed`,
    /// `on_broken`, `on_neighbour_changed`, `on_random_tick`): a script id,
    /// `"name"` for this mod's `scripts/name.luau`. See `docs/scripting.md`.
    #[serde(default)]
    #[schemars(extend("x-ref" = "scripts"))]
    pub script: Option<String>,
    /// What it must rest on: a plant on the blocks listed, under it, or a
    /// block hung on a wall on any solid face on the side it's hung on. It
    /// can only be placed where that holds, and it breaks when it stops
    /// holding.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub support: Option<SupportsDef>,
    /// Whether it leaves what it `drops` lying where it was when it breaks
    /// for losing its `support`. Default false: it's lost, unless a player
    /// mined what it rested on and could carry it.
    #[serde(default)]
    pub drops_unsupported: bool,
    /// What breaking it gives: items, each by chance and in the states a
    /// `when` matches. Left out, its own item; `[]`, nothing.
    #[serde(default)]
    pub drops: Option<Vec<DropDef>>,
    /// The material it counts as made of: whose tool mines it, and whose
    /// sounds it makes where it names none. Left out, the one that counts
    /// most in its `hardness`; a block whose hardness is a number needs this
    /// to have one. `{property}` is that property's material, and `#tag` any
    /// of those with the tag, which must all need the same kind of tool.
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub made_of: Option<String>,
    /// The tool it needs, over what its material says: only one of its
    /// `kind` and at least its `level` does it any damage. Left out, its
    /// material's `tool`, and by hand if that has none.
    #[serde(default)]
    pub tool: Option<BlockToolDef>,
    /// What it sounds like broken, placed, mined and walked on. What it
    /// leaves out is its materials' (its `made_of`'s, then the first of
    /// its material properties' with one).
    #[serde(default)]
    pub sounds: Option<BlockSoundsDef>,
    /// The particles that come off it hit and broken. What it leaves out
    /// is its materials', as with `sounds`.
    #[serde(default)]
    pub particles: BlockParticlesDef,
    /// Particles it gives off all the time, seen near it. Set it in a
    /// variant for only some of its states. Not for a fluid.
    #[serde(default)]
    pub gives_off: Option<GivesOffDef>,
    /// Groups it's in, which shapes (and anything else naming blocks by
    /// `#tag`) pick blocks by. Names aren't qualified with the mod, so
    /// another mod's shapes reach it.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Set for a block a shape made from another (see [`BlockShapeDef`]): its
    /// weight is its block's times the share of its voxel its boxes
    /// fill, and the rest of the voxel is room for fluid.
    #[serde(skip)]
    pub cut: bool,
}

/// `shapes/<name>.json5`: a form other blocks are cut into, such as a
/// slab or stairs. Every block it names gets a block of this shape,
/// `<shape id>(<block id>)` (`defaria:slab(defaria:stone)`), looking and
/// weighing like it but shaped by the shape's models, with the block's
/// properties (but those it marks `shaped: false`) and the shape's own.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BlockShapeDef {
    /// `{block}` is the block's own name, and `{property}` works as in a
    /// block's: `"{block} Slab"`.
    pub name: String,
    /// The blocks it's made from: ids, and `#tag` for every block with the
    /// tag.
    #[schemars(extend("x-ref" = "blocks"))]
    pub blocks: OneOrMany,
    /// The shape's own properties, beside the block's: plain values only.
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyDef>,
    /// `{property}` is replaced by its value.
    #[schemars(extend("x-ref" = "models"))]
    pub model: String,
    #[serde(default)]
    pub rotate: Option<[i32; 3]>,
    /// As a block's; after the block's own, which can only change its
    /// textures, name, light and render.
    #[serde(default)]
    pub variants: Vec<VariantDef>,
    /// The category its blocks are listed under, if not their block's.
    #[serde(default)]
    #[schemars(extend("x-ref" = "categories"))]
    pub category: Option<String>,
    /// How each block is cut into it. Left out, only recipes of their own
    /// make its blocks.
    #[serde(default)]
    pub recipe: Option<ShapeRecipeDef>,
}

/// A shape's `recipe`: every block the shape is made from is cut into it
/// this way, each combination of materials into the same. A recipe file
/// that also makes one of its blocks from the block it's cut from replaces
/// it there, for the tags they share (unless the file's is `hidden`).
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ShapeRecipeDef {
    /// Who makes it, as a recipe's: `hand` for the player.
    pub tags: OneOrMany,
    /// How many of the block it takes. Default 1.
    #[serde(default)]
    pub takes: Option<u32>,
    /// How many of the shape's blocks it makes. Default 1.
    #[serde(default)]
    pub makes: Option<u32>,
    /// How long it takes, in seconds.
    pub time: f32,
}

/// Some of an item, as a block drops it or a recipe gives it: `count` of
/// `item` (a number, or `[min, max]` for a number picked between them),
/// with these property values and the rest its defaults, `chance` of the
/// time.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct DropDef {
    #[schemars(extend("x-ref" = "items"))]
    pub item: String,
    /// The item's property values; `"{property}"` is the broken block's
    /// value of a property (its wood, for a log's).
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    /// How many: a number (default 1), or `[min, max]`.
    #[serde(default)]
    pub count: Option<CountDef>,
    /// How likely, over 0 and at most 1 (the default, always).
    #[serde(default)]
    pub chance: Option<f32>,
    /// The block's states it drops from, as in a variant's `when`. Left
    /// out, all of them.
    #[serde(default)]
    pub when: BTreeMap<String, Condition>,
    /// The tool it takes: it drops only when mined with one of this kind,
    /// of this level or more. With neither tool condition, any tool or hand.
    #[serde(default)]
    pub tool: Option<MaterialToolDef>,
    /// Skip this drop with a matching tool of at least this level.
    /// Use instead of `tool` for what gathering by hand gives.
    #[serde(default)]
    pub unless_tool: Option<MaterialToolDef>,
}

/// How many of an item: a number, or `[min, max]`, any number between them
/// as likely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountDef {
    Fixed(u32),
    Range(u32, u32),
}

/// A block's `support`: the blocks it can stand on (under it), a
/// matcher, or a rule with a side and what holds it there.
#[derive(Debug, Clone)]
pub enum SupportsDef {
    Blocks(MatcherDef),
    Rule(SupportRuleDef),
}

/// A `support` written as an object: a rule if it has `side`, `blocks`
/// or `solid`, a matcher's object form otherwise.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct SupportMap {
    #[serde(default)]
    side: Option<String>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    blocks: Option<MatcherDef>,
    #[serde(default)]
    solid: bool,
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    block: Option<MatcherDef>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    item: Option<MatcherDef>,
    #[serde(default)]
    when: BTreeMap<String, Condition>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    materials: Option<OneOrMany>,
    #[serde(default)]
    not: Option<MatcherDef>,
}

impl Forms for SupportsDef {
    const EXPECTING: &'static str = "a matcher of blocks, or `{ side, blocks, solid }`";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        MatcherDef::from_str(value).map(SupportsDef::Blocks)
    }

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        MatcherDef::from_seq(s).map(SupportsDef::Blocks)
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        let m: SupportMap = map(m)?;
        let matcher = MatcherMap {
            block: m.block,
            item: m.item,
            when: m.when,
            materials: m.materials,
            not: m.not,
        };
        if m.side.is_none() && m.blocks.is_none() && !m.solid {
            return MatcherDef::try_from(matcher)
                .map(SupportsDef::Blocks)
                .map_err(de::Error::custom);
        }
        let matcher_fields = matcher.block.is_some()
            || matcher.item.is_some()
            || matcher.not.is_some()
            || matcher.materials.is_some()
            || !matcher.when.is_empty();
        if matcher_fields {
            return Err(de::Error::custom(
                "a `support` rule names its blocks in `blocks`: `{ side, blocks }`",
            ));
        }
        Ok(SupportsDef::Rule(SupportRuleDef {
            side: m.side,
            blocks: m.blocks,
            solid: m.solid,
        }))
    }
}

/// A `support` rule: the side the block rests on (`"down"` if left out,
/// a direction, or `"{property}"` for a property whose values are
/// directions), and what holds it there: the `blocks` a matcher
/// matches, or, with `solid`, any block whose face toward it is solid
/// (covers that side).
#[derive(Debug, Clone)]
pub struct SupportRuleDef {
    pub side: Option<String>,
    pub blocks: Option<MatcherDef>,
    pub solid: bool,
}

/// Which blocks, or which items, something takes: the one shape every
/// mod file matches blocks and items with (see "Matching blocks and
/// items" in `docs/modding.md`, and [`crate::content::matcher`]).
///
/// - `"stone"`: a block's or item's id; `"#rock"`: every one with the tag.
/// - `[...]`: any of a list of matchers.
/// - `{ not: ... }`: anything a matcher doesn't match.
/// - `{ block, when, materials }` (`item` in place of `block` for items):
///   the states `block` matches (left out, any) whose properties match
///   `when`, and with `materials`, that have a material property that's
///   one of them (an id or `#tag`).
#[derive(Debug, Clone, PartialEq)]
pub enum MatcherDef {
    Id(String),
    Any(Vec<MatcherDef>),
    Not(Box<MatcherDef>),
    Fields(MatchFields),
}

/// A matcher's object form: `{ block, when, materials }` or `{ item, ... }`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchFields {
    /// What it narrows: `block` in a block matcher, `item` in an item's.
    /// Left out, every block or item.
    pub of: Option<Box<MatcherDef>>,
    /// Whether `of` was written `item` rather than `block`.
    pub item: bool,
    /// What each property must be. A state whose block or item lacks a
    /// property it names doesn't match.
    pub when: BTreeMap<String, Condition>,
    /// Material ids or `#tags`: a state matches if one of its material
    /// properties is one of them.
    pub materials: Option<OneOrMany>,
}

/// A matcher's object form as written, before it's told apart (by
/// [`MatcherDef::try_from`]): from a mod file, or a script's table.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct MatcherMap {
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub block: Option<MatcherDef>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub item: Option<MatcherDef>,
    #[serde(default)]
    pub when: BTreeMap<String, Condition>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub materials: Option<OneOrMany>,
    #[serde(default)]
    pub not: Option<MatcherDef>,
}

impl TryFrom<MatcherMap> for MatcherDef {
    type Error = &'static str;

    fn try_from(map: MatcherMap) -> Result<Self, Self::Error> {
        if let Some(not) = map.not {
            if map.block.is_some()
                || map.item.is_some()
                || !map.when.is_empty()
                || map.materials.is_some()
            {
                return Err("`not` stands on its own: `{ not: ... }`");
            }
            return Ok(MatcherDef::Not(Box::new(not)));
        }
        if map.block.is_some() && map.item.is_some() {
            return Err("a matcher has `block` or `item`, not both");
        }
        let item = map.item.is_some();
        let of = map.block.or(map.item).map(Box::new);
        if of.is_none() && map.when.is_empty() && map.materials.is_none() {
            return Err(
                "an empty matcher matches nothing: give it `block`/`item`, `when` or `materials`",
            );
        }
        Ok(MatcherDef::Fields(MatchFields {
            of,
            item,
            when: map.when,
            materials: map.materials,
        }))
    }
}

/// A block's `machine`: what it connects to and what it holds.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct MachineDef {
    /// What its single tank does in irrigation. Soil and collectors catch
    /// rain. A sprinkler can water nearby soil from its own tank.
    #[serde(default)]
    pub irrigation: Option<Irrigation>,
    /// Slot group for rechargeable items. Shares the energy buffer's max_in
    /// watts between cells in slot order.
    #[serde(default)]
    pub charges: Option<String>,
    /// Its faces that conduits join, each on a network kind with a role.
    #[serde(default)]
    pub ports: Vec<PortDef>,
    /// The energy it stores, and how fast it takes and gives it.
    #[serde(default)]
    pub energy: Option<EnergyDef>,
    /// Its fluid tanks, by name.
    #[serde(default)]
    pub tanks: BTreeMap<String, TankDef>,
    /// Its item slots: how many in each named group, or `{ count, size,
    /// label }` for slots that hold more or less than 100, or a group its
    /// screen calls something else. `{ max_weight }` is a group limited by
    /// weight alone, with as many slots as it needs. `storage: true` is a
    /// group that only keeps items, which the player can tell what to keep.
    #[serde(default)]
    pub slots: BTreeMap<String, SlotGroupDef>,
    /// How many containers deep its slots go, itself included, 1 to 3: a
    /// container is an item whose block has slots, empty or not. Default 3,
    /// a crate in a crate in a crate; 1 takes no containers.
    #[serde(default)]
    pub nesting: Option<u32>,
    /// The property values it has while it's working, such as
    /// `{ lit: "true" }`. When it stops, they go back to the block's
    /// defaults.
    #[serde(default)]
    pub active_state: BTreeMap<String, String>,
    /// The recipes it runs: a recipe tag or a list of them, or
    /// `{ tags, inputs, outputs, speed, energy, power, choose, ahead }` naming where it takes
    /// and puts things, and how fast it runs them.
    #[serde(default)]
    pub recipes: Option<MachineRecipesDef>,
    /// Creative and test machines: keeps a slot group full of an item,
    /// out of nothing, for item networks to carry.
    #[serde(default)]
    pub emits: Option<EmitsDef>,
    /// It burns items for energy: those with the stat it names, one at a
    /// time from a slot group, each making `power` watts into its energy
    /// buffer for as many seconds as the stat says.
    #[serde(default)]
    pub burns: Option<BurnsDef>,
    /// The property, whose values are sides, that says which way it
    /// faces: what relative port faces (`front`, `back`, `left`,
    /// `right`) and a pump or outlet go by.
    #[serde(default)]
    pub facing: Option<String>,
    /// Lets its script mine one matching block into its slots with
    /// `m:drill()` in `on_tick`. It needs energy and a slot group.
    #[serde(default)]
    pub drill: Option<DrillDef>,
    /// It draws fluid from the world in front of it into a tank.
    #[serde(default)]
    pub pump: Option<PumpDef>,
    /// It pours fluid from a tank into the world in front of it.
    #[serde(default)]
    pub outlet: Option<FluidMoverDef>,
    /// It shows how full a tank is, and what it holds, by properties it
    /// sets.
    #[serde(default)]
    pub gauge: Option<GaugeDef>,
    /// The sound (`sounds/`) it makes while it's working, looped from
    /// where it is: while it's in its `active_state`, which it needs.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub sound: Option<String>,
}

/// A group of a machine's slots: how many, or `{ count, size, label,
/// storage }`, or `{ max_weight, label, storage }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotGroupDef {
    pub count: Option<u32>,
    pub size: Option<u32>,
    pub max_weight: Option<u32>,
    pub label: Option<String>,
    pub storage: bool,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct SlotGroupSpec {
    /// How many slots, 1 to 256. Leave it out for a group with a
    /// `max_weight`.
    #[serde(default)]
    count: Option<u32>,
    /// Maximum count and weight per slot, 1 to 10000. Default 100. An overweight item fits alone. A `unique`
    /// item takes a slot of its own whatever the size.
    #[serde(default)]
    size: Option<u32>,
    /// What everything in the group may weigh together, 1 to 10000, instead
    /// of a `count` and `size`: it holds any number of any kinds of item up
    /// to that, as the player's inventory does. Not for slots a machine's
    /// recipes or fuel use.
    #[serde(default)]
    max_weight: Option<u32>,
    /// What the machine's screen calls the group. Left out, its name in
    /// title case.
    #[serde(default)]
    label: Option<String>,
    /// It only keeps items. Tubes bring it what no machine on them uses,
    /// and the player can say on its screen which kinds tubes bring it and
    /// how many of each. Not for slots the machine's recipes, fuel or
    /// charging use. Default false.
    #[serde(default)]
    storage: bool,
}

/// What a machine's script can reach with `m:drill()`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct DrillDef {
    /// The blocks it can mine. Only mineable states that drop themselves
    /// and have no block entity or script.
    #[schemars(extend("x-ref" = "blocks"))]
    pub blocks: MatcherDef,
    /// Blocks to each side in X and Z, 0 to 2. A radius of 1 cuts a 3 by 3 shaft.
    pub radius: u32,
    /// How many layers below the machine it can reach, 1 to 32.
    pub depth: u32,
    /// Joules spent per block mined, at least 1.
    pub energy: u32,
    /// The slot group that receives the block. Left out, the only one.
    #[serde(default)]
    pub slots: Option<String>,
}

/// A machine's `pump`: how fast it draws, how far it reaches, and which
/// tank it fills.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PumpDef {
    /// Blocks of fluid a second.
    pub rate: f32,
    /// The tank it fills. Left out, the machine's only tank.
    #[serde(default)]
    pub tank: Option<String>,
    /// How many blocks from the voxel in front of it (sideways and down,
    /// added up) it draws fluid from, 0 to 32. It looks through at most 8
    /// voxels for each block, so it reaches the whole way only along
    /// something narrow. Default 8.
    #[serde(default = "default_pump_reach")]
    pub reach: u32,
}

fn default_pump_reach() -> u32 {
    8
}

/// A machine's `outlet`: how fast, and which tank.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct FluidMoverDef {
    /// Blocks of fluid a second.
    pub rate: f32,
    /// The tank it drains. Left out, the machine's only tank.
    #[serde(default)]
    pub tank: Option<String>,
}

/// A machine's `gauge`: the properties it sets from a tank.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct GaugeDef {
    /// The tank it shows. Left out, the machine's only tank.
    #[serde(default)]
    pub tank: Option<String>,
    /// A property with values `0` up to some number, set to how full the
    /// tank is, rounded up so any fluid shows.
    #[serde(default)]
    pub level: Option<String>,
    /// A property of `fluids`, set to the fluid the tank holds, where
    /// that's one of them.
    #[serde(default)]
    pub fluid: Option<String>,
}

/// A machine's `recipes`: the tags of the recipes it runs (any recipe with
/// one of them), and the slot groups and tanks it takes inputs from and
/// puts outputs in.
#[derive(Debug, Clone)]
pub struct MachineRecipesDef {
    pub tags: Vec<String>,
    /// Slot groups and tanks, by name. Left out, whichever are called
    /// `input`.
    pub inputs: Option<Vec<String>>,
    /// Left out, whichever are called `output`.
    pub outputs: Option<Vec<String>>,
    /// Left out, 1.
    pub speed: Option<f32>,
    /// Left out, 1.
    pub energy: Option<f32>,
    /// Left out, 0.
    pub power: Option<u32>,
    pub choose: bool,
    /// Left out, 1.
    pub ahead: Option<u32>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct MachineRecipesSpec {
    tags: OneOrMany,
    #[serde(default)]
    inputs: Option<Vec<String>>,
    #[serde(default)]
    outputs: Option<Vec<String>>,
    /// How many times as fast as a recipe's `time` it runs, over 0.
    /// Default 1. A recipe takes the same energy, sooner.
    #[serde(default)]
    speed: Option<f32>,
    /// How many times the energy a recipe takes it uses, at least 0.
    /// Default 1. What a recipe makes stays the same.
    #[serde(default)]
    energy: Option<f32>,
    /// Watts it uses while it runs a recipe that says nothing of energy,
    /// such as one made by hand. Default 0.
    #[serde(default)]
    power: Option<u32>,
    /// The player chooses on its screen what it makes, among the recipes
    /// they know. It makes nothing else and takes in only what that needs.
    /// Default false: it makes whatever its inputs allow.
    #[serde(default)]
    choose: bool,
    /// With `choose`, how many times what it takes of each item tubes bring
    /// it: over 1, the next is there as it finishes one. Default 1.
    #[serde(default)]
    ahead: Option<u32>,
}

/// `recipes/<name>.json5`: what a recipe takes and makes, and who makes
/// it: machines whose `recipes` name one of its tags, and the player, by
/// hand, for one tagged `hand`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RecipeDef {
    /// Minimum fuel heat for each tick in a burner. Zero by default.
    /// Machines without a burner can run the same recipe without fuel.
    #[serde(default)]
    pub min_heat: u32,
    /// Which machines run it: those whose `recipes` name one of these.
    pub tags: OneOrMany,
    /// Names for materials, each a material, `#tag` or a list of them. The
    /// recipe is made once for each combination, with `{name}` in the
    /// inputs and outputs filled with the material's id.
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub materials: BTreeMap<String, OneOrMany>,
    pub inputs: Vec<RecipeInputDef>,
    #[serde(default)]
    pub outputs: Vec<RecipeOutputDef>,
    /// For a `hand` recipe: the worn tool it mends, which needs no
    /// outputs. Its inputs are what mending it takes.
    #[serde(default)]
    pub repair: Option<RecipeRepairDef>,
    /// Also does it to every shape its blocks are cut into (`shapes/`):
    /// a recipe that dyes wool dyes its slabs and stairs too, as many of
    /// them as the blocks it takes are cut into. Default false.
    #[serde(default)]
    pub shapes: bool,
    /// Only learned by analysing an item that `teaches` it (or from a
    /// script's `player:learn`), never from its ingredients: an extra or
    /// shortcut recipe found in ruins. Default false.
    #[serde(default)]
    pub hidden: bool,
    /// How long it takes, in seconds.
    pub time: f32,
}

/// The tool a recipe mends (see [`RecipeDef::repair`]): the most worn
/// copy the player carries of the items it matches.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RecipeRepairDef {
    /// The tools it mends, a matcher, as an item input's `item`; each must
    /// wear (have a `tool.durability`). The part a tool wears out by
    /// (`parts`) is mended on its own and on every tool that has it.
    #[schemars(extend("x-ref" = "items"))]
    pub item: MatcherDef,
    /// What their properties must be, as in an item input's `when`.
    #[serde(default)]
    pub when: BTreeMap<String, Condition>,
    /// Materials (ids or `#tags`) one of their material properties must
    /// be, as in an item input's `materials`.
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub materials: Option<OneOrMany>,
    /// How much of its durability one repair gives back, over 0 and at
    /// most 1 (the default, as good as new).
    #[serde(default)]
    pub share: Option<f32>,
}

/// One of a recipe's inputs: some of an item, an amount of a fluid, or
/// energy.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RecipeInputDef {
    /// For an item: needed, but not used up (a hammer, a mould).
    #[serde(default)]
    pub keep: Option<bool>,
    /// The items it takes, a matcher, any of which does: an id, `"#tag"`,
    /// a list and so on. With `when` and `materials` beside it, it's a
    /// matcher's object form, `{ item, when, materials }`.
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub item: Option<MatcherDef>,
    /// For an item, what its properties must be, as in a variant's `when`.
    /// Properties it leaves out can be anything.
    #[serde(default)]
    pub when: BTreeMap<String, Condition>,
    /// For an item, materials (ids or `#tags`) one of its material
    /// properties must be.
    #[serde(default)]
    #[schemars(extend("x-ref" = "materials"))]
    pub materials: Option<OneOrMany>,
    /// How many of the item. Default 1.
    #[serde(default)]
    pub count: Option<u32>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub fluid: Option<String>,
    /// How much of the fluid, in blocks.
    #[serde(default)]
    pub amount: Option<f32>,
    /// Joules drawn from the machine's energy buffer, evenly over the
    /// recipe's time.
    #[serde(default)]
    pub energy: Option<u64>,
}

/// One of a recipe's outputs: some of an item, an amount of a fluid, or
/// energy.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RecipeOutputDef {
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub item: Option<String>,
    /// For an item, its property values; the rest are its defaults.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    /// How many of the item: a number (default 1), or `[min, max]`, as a
    /// block's drops.
    #[serde(default)]
    pub count: Option<CountDef>,
    /// For an item, how likely, over 0 and at most 1 (the default), as a
    /// block's drops.
    #[serde(default)]
    pub chance: Option<f32>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub fluid: Option<String>,
    /// How much of the fluid, in blocks.
    #[serde(default)]
    pub amount: Option<f32>,
    /// Joules made into the machine's energy buffer, evenly over the
    /// recipe's time: a generator.
    #[serde(default)]
    pub energy: Option<u64>,
}

/// A face, or several, of a machine that conduits of one network kind join.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PortDef {
    /// Sides (`up`, `north`, ...), which turn with the block's `rotate`,
    /// or sides relative to its `facing` property (`front`, `back`,
    /// `left`, `right`).
    pub faces: Vec<PortFace>,
    /// The network kind, such as `"electric"`.
    #[schemars(extend("x-ref" = "networks"))]
    pub network: String,
    /// What it does on the network.
    pub role: PortRole,
    /// The tank a fluid port fills or drains. Left out, the machine's only
    /// tank.
    #[serde(default)]
    pub tank: Option<String>,
    /// The slot group an item port fills or takes from. Left out, the
    /// machine's only group.
    #[serde(default)]
    pub slots: Option<String>,
    /// For an item port, the items it passes, a matcher: an input takes
    /// only these from the network, an output offers only these. Left
    /// out, any.
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub filter: Option<MatcherDef>,
}

/// A creative machine's endless supply of one item.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct EmitsDef {
    /// The item's id, in its default state.
    #[schemars(extend("x-ref" = "items"))]
    pub item: String,
    /// The slot group kept full of it. Left out, the machine's only group.
    #[serde(default)]
    pub slots: Option<String>,
}

/// A machine's `burns`: what it burns, where from, and how much it makes.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BurnsDef {
    /// Optional item stat giving a fuel's heat level in whole numbers.
    /// Without the stat, the fuel provides ordinary heat (level zero).
    #[serde(default)]
    pub heat_stat: Option<String>,
    /// The stat of an item (or of the block it places) that says it burns
    /// here, and for how many seconds: the base game's is `fuel`. One of
    /// its `stats`, not `hardness` or `weight`.
    pub stat: String,
    /// The slot group it burns from. Left out, the machine's only group.
    #[serde(default)]
    pub slots: Option<String>,
    /// The watts it makes while it burns, at least 20. Its energy
    /// buffer holds at least a network tick's worth (a twentieth).
    pub power: u32,
}

/// A machine face as a port names it.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PortFace {
    Up,
    Down,
    North,
    South,
    East,
    West,
    /// The side its `facing` property names.
    Front,
    /// The side opposite the front.
    Back,
    /// The machine's own left, facing out of its front.
    Left,
    /// The machine's own right.
    Right,
}

/// What a port does on its network. Each solver takes some of them:
/// energy `produce`, `consume` and `store`; fluid and item `input`,
/// `output` and `store`.
#[derive(
    serde::Serialize, Deserialize, JsonSchema, Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash,
)]
#[serde(rename_all = "lowercase")]
pub enum PortRole {
    /// Energy: gives the network energy from its buffer (a generator).
    Produce,
    /// Energy: takes energy from the network into its buffer (a lamp).
    Consume,
    /// Takes in and gives out both, as the network has too much or too
    /// little: a battery, a tank, a crate.
    Store,
    /// Fluid or items: takes them from the network (an outlet, a
    /// furnace's input).
    Input,
    /// Fluid or items: gives them to the network (a pump, a furnace's
    /// output).
    Output,
}

impl PortRole {
    /// Whether things go from the machine into the network through it.
    pub fn gives(self) -> bool {
        matches!(self, PortRole::Produce | PortRole::Output | PortRole::Store)
    }

    /// Whether things come from the network into the machine through it.
    pub fn takes(self) -> bool {
        matches!(self, PortRole::Consume | PortRole::Input | PortRole::Store)
    }

    /// Whether a network run by `solver` has ports with this role.
    pub fn fits(self, solver: Solver) -> bool {
        match solver {
            Solver::Energy => matches!(
                self,
                PortRole::Produce | PortRole::Consume | PortRole::Store
            ),
            Solver::Fluid | Solver::Item => {
                matches!(self, PortRole::Input | PortRole::Output | PortRole::Store)
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PortRole::Produce => "produce",
            PortRole::Consume => "consume",
            PortRole::Store => "store",
            PortRole::Input => "input",
            PortRole::Output => "output",
        }
    }
}

/// A machine's energy buffer, in joules, rates in watts.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct EnergyDef {
    /// The most it holds.
    pub capacity: Attribute,
    /// The most it takes in a second.
    #[serde(default = "zero")]
    pub max_in: Attribute,
    /// The most it gives in a second.
    #[serde(default = "zero")]
    pub max_out: Attribute,
    /// What it makes on its own each second, into its buffer while there's
    /// room: a creative generator.
    #[serde(default = "zero")]
    pub generate: Attribute,
    /// The most its script may make each second, with
    /// `m.energy:generate(n)` in `on_tick`: a generator whose output
    /// depends on its surroundings. See `docs/scripting.md`.
    #[serde(default = "zero")]
    pub max_generate: Attribute,
    /// What it uses up each second while it's working; it works (and is
    /// in its `active_state`) only while its buffer pays for it: a
    /// powered lamp. With some of the power it needs, it's steadily lit
    /// or dark rather than blinking.
    #[serde(default = "zero", rename = "use")]
    pub uses: Attribute,
}

fn zero() -> Attribute {
    Attribute::Fixed(0.0)
}

/// One of a machine's fluid tanks.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct TankDef {
    /// How much it holds, in blocks of fluid.
    pub capacity: Attribute,
    /// The fluids (blocks with `fluid`) it takes: each a fluid, or `#tag`
    /// for every fluid with that tag. Left out, any.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub accepts: Option<OneOrMany>,
    /// What the machine's screen calls it. Left out, its name in title
    /// case.
    #[serde(default)]
    pub label: Option<String>,
}

/// How a single tank connects to rainfall and irrigation.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Irrigation {
    Soil,
    Collector,
    Sprinkler,
}

/// A block's block entity: what a new one starts with.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BlockEntityDef {
    /// Let block:set make a fresh one from a plain block, for example
    /// when tilling the ground. Never permits replacing a block entity.
    #[serde(default)]
    pub script_placeable: bool,
    /// Plain data to start with, by key: numbers, strings, booleans, lists
    /// and tables of them.
    #[serde(default)]
    pub data: Option<BTreeMap<String, Value>>,
}

/// A block's `loads_chunks`: how far around its chunk it keeps loaded.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LoadsChunksDef {
    /// Chunks from its own: sideways (a circle, as a player's area is),
    /// and up and down. 0 is its own chunk alone.
    pub radius: i32,
    /// For a machine: only while it's working. Idle for ten seconds, it
    /// keeps only its own chunk running, so what feeds it there can start
    /// it again, and it loads the rest once it's worked for ten more. The
    /// machine needs an `active_state`. Default false.
    #[serde(default)]
    pub while_active: bool,
}

/// A block's `conduit`: the network kind it carries, and how much.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ConduitDef {
    /// The network kind, such as `"electric"` (`networks/electric.json5`).
    #[schemars(extend("x-ref" = "networks"))]
    pub network: String,
    /// Conduits with a group join only conduits of the same group, and
    /// those without one only others without: coloured cables side by
    /// side. `{property}` is filled per state.
    #[serde(default)]
    pub group: Option<String>,
    /// What one of it holds, in the solver's units: for a tube, how many
    /// items are in it at once.
    pub capacity: Attribute,
    /// What it passes on a second, in the solver's units: for a tube,
    /// items, which go through it at as many blocks a second.
    pub throughput: Attribute,
    /// For a pipe: the hottest fluid it carries, against a fluid's
    /// `temperature`. Left out, any.
    #[serde(default)]
    pub max_temperature: Option<Attribute>,
    /// It holds cables strung through the air to others like it, which
    /// join them as if they touched: a power pole. Only on a network whose
    /// solver is `energy`, for now.
    #[serde(default)]
    pub spans: Option<SpansDef>,
}

/// A conduit's `spans`: the cables it holds to others of its network kind
/// and group that hold them too. One placed is strung to the nearest of
/// each line in reach that it isn't on yet, and a wrench used on one and
/// then another strings or takes down the cable between them.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct SpansDef {
    /// How far its cables reach, in blocks, 2 to 64. Between two that
    /// differ, the shorter.
    pub reach: u32,
    /// What they're drawn in the color of: a texture, as the block's own
    /// are named, by its average. One between two that differ is between
    /// their colors, and as thick and slack as both are on average.
    pub texture: TextureRef,
    /// How many cables it holds, 1 to 16. Default 6.
    #[serde(default = "six")]
    pub most: u32,
    /// Where they hang from, in blocks within its own, as a model's
    /// corners are. Default its middle, `[0.5, 0.5, 0.5]`.
    #[serde(default = "block_middle")]
    pub at: [f32; 3],
    /// How thick they're drawn, in blocks, over 0 and up to 0.5. Default
    /// 0.0625.
    #[serde(default = "one_sixteenth")]
    pub thickness: f32,
    /// How far down a cable's middle hangs, as a part of its length, 0 to
    /// 0.5. Default 0.05.
    #[serde(default = "slight_sag")]
    pub sag: f32,
}

fn six() -> u32 {
    6
}

fn block_middle() -> [f32; 3] {
    [0.5; 3]
}

fn one_sixteenth() -> f32 {
    0.0625
}

fn slight_sag() -> f32 {
    0.05
}

/// `networks/<name>.json5`: a kind of network conduits form.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct NetworkDef {
    pub name: String,
    /// The engine's solver that runs it.
    pub solver: Solver,
    /// The color its lines are marked in while a player looks one over
    /// with a wrench or a conduit in hand, as `"#rrggbb"`. Left out,
    /// they aren't marked.
    #[serde(default)]
    pub color: Option<String>,
}

/// The engine's network solvers.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Solver {
    /// Energy: producers, consumers and storage (#112).
    Energy,
    /// One shared tank of one fluid (#113).
    Fluid,
    /// Items moved between machines (#120).
    Item,
}

/// How a fluid flows and what it's like to be in. Amounts are in blocks: 1
/// is a full block.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FluidDef {
    /// Flow steps a second.
    pub rate: f32,
    /// How fast it flows: the most that passes through an opening, in
    /// blocks a second for each block of it that's wet; and how quickly a
    /// body of it levels.
    pub speed: f32,
    /// The most that falls from a cell into the one below in a step.
    pub fall: f32,
    /// The thinnest layer that still spreads onto dry ground. Thinner, it
    /// stays put, unless it can run over an edge.
    pub film: f32,
    /// The smallest difference between two cells that flows from one to
    /// the other. Below it the surface counts as level.
    pub ripple: f32,
    /// How fast the player moves in it, from 0 to 1 of walking speed.
    pub move_speed: f32,
    /// What the view looks like with the eyes in it.
    pub view: FluidViewDef,
    /// How fast a film of it evaporates under open sky, in blocks a
    /// second, from 0 (it doesn't, the default) to 1.
    #[serde(default)]
    pub evaporation: f32,
    /// How hot it is, in kelvin: a pipe with a lower `max_temperature`
    /// doesn't carry it. Left out, every pipe does.
    #[serde(default)]
    pub temperature: Option<f32>,
    /// The sound (`sounds/`) it makes where it's flowing (falling, or
    /// running downhill), looped, louder the more of it flows nearby.
    /// Still fluid is silent.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub sound: Option<String>,
}

/// `particles/<name>.json5`: a burst of particles, which other content
/// names to show something happening (a reaction's `particles`). Each
/// particle is a small square that faces the camera.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ParticlesDef {
    /// How many particles each burst makes, 1 to 64.
    pub count: usize,
    /// Their colours, as `#rrggbb`: each particle takes one at random.
    /// Left out, they're picked from the texture of the block they come
    /// off, or white if it's no block they come off.
    #[serde(default)]
    pub colors: Vec<String>,
    /// Show at full brightness. On a luminous block with no colours listed,
    /// use the block's light colour.
    #[serde(default)]
    pub unlit: bool,
    /// Seconds per sideways swing and tumble, 0.25 to 10. Omit for straight flight.
    #[serde(default)]
    pub flutter: Option<f32>,
    /// How far from the middle they start, each way, in blocks.
    #[serde(default)]
    pub spread: f32,
    /// How fast they fly outward, at most, in blocks a second.
    #[serde(default)]
    pub speed: f32,
    /// How fast they rise to start with, in blocks a second.
    #[serde(default)]
    pub lift: f32,
    /// How fast they fall faster, in blocks a second each second;
    /// negative rises (steam).
    #[serde(default)]
    pub gravity: f32,
    /// How long each lasts, in seconds (each between this and half again).
    pub life: f32,
    /// How wide each is, in blocks.
    pub size: f32,
}

/// `reactions/<name>.json5`: what two fluids do where they meet.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReactionDef {
    /// The fluid whose voxel is used up whole where they meet.
    #[schemars(extend("x-ref" = "blocks"))]
    pub fluid: String,
    /// The fluid it meets.
    #[schemars(extend("x-ref" = "blocks"))]
    pub with: String,
    /// The block `fluid`'s voxel turns into, if it holds at least
    /// `at_least`. With less, it's used up and leaves nothing.
    #[schemars(extend("x-ref" = "blocks"))]
    pub makes: String,
    /// In blocks, from 0 to 1.
    pub at_least: f32,
    /// How much of `with`'s voxel it uses up for each block of `fluid`, in
    /// blocks, from 0 to 1: in proportion to how much of `fluid` there
    /// was, and all of it, if the voxel holds less.
    pub uses: f32,
    /// A particle effect (`particles/`) shown where they meet: steam, say.
    #[serde(default)]
    #[schemars(extend("x-ref" = "particles"))]
    pub particles: Option<String>,
}

/// A block state, by its block and the values of the properties it
/// doesn't leave at their defaults.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StateDef {
    #[schemars(extend("x-ref" = "blocks"))]
    pub block: String,
    /// A material property's value is a material id, which a reference in
    /// the same mod can leave the mod out of.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
}

/// A block's `ship`: the job it does on a ship. At least one of these.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ShipPartDef {
    /// It's the seat a ship is flown from: a ship is what's joined to its
    /// one seat, which must be in an enclosed cabin.
    #[serde(default)]
    pub seat: bool,
    /// It lifts the ship, burning fuel.
    #[serde(default)]
    pub thruster: Option<ThrusterDef>,
    /// How many travellers it keeps alive on a trip.
    #[serde(default)]
    pub life_support: u32,
}

/// A block that lifts a ship.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ThrusterDef {
    /// The weight it lifts where `gravity` is 1. Where it's half that, it
    /// lifts twice as much.
    pub lift: Attribute,
    /// Blocks of fuel it burns for each unit of the ship's weight and each
    /// step of the trip (see a planet's `space`): 0.01 is a block for
    /// every 100. A ship with several kinds burns their average, by lift.
    pub burn: Attribute,
    /// The fluids it burns: each a fluid's id, or `#tag` for every fluid
    /// with the tag. A ship's fuel is what its tanks hold of what any of
    /// its thrusters burns.
    #[schemars(extend("x-ref" = "blocks"))]
    pub fuel: OneOrMany,
}

/// A block's `launch_pad`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct LaunchPadDef {
    /// The most blocks long and wide a pad of it may be, 1 to 32: how wide
    /// a ship can be.
    pub max_size: u32,
    /// How many blocks high a ship on it can be, 1 to 32.
    pub height: u32,
    /// The colours the ship is outlined in.
    pub outline: ShipOutlineDef,
}

/// The colours a ship on a launch pad is outlined in, as `"#rrggbb"`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ShipOutlineDef {
    /// Around everything that would lift.
    pub ship: String,
    /// Around what stops it, seen through walls: gaps in the cabin, and
    /// blocks in the way.
    pub problem: String,
}

/// A planet's `space`: where it is for ships, and what leaving it takes.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpaceDef {
    /// Suggested landing coordinates [x, y, z], at the middle of the ship's bottom.
    pub landing: [i32; 3],
    /// How far to search each way from the aim point for a clear landing, 1 to 24 blocks.
    pub radius: u32,
    /// Seconds in flight to this planet, including lift-off, from 2 to 60.
    pub flight_seconds: f32,
    /// Its place in the system, in steps: a trip is as many steps long as
    /// two planets' orbits differ by.
    pub orbit: f32,
    /// How many steps of fuel leaving it takes where its `gravity` is 1,
    /// on top of the trip's. With half the gravity, it takes half.
    pub climb: f32,
}

/// A structure at a known position, independent of seed and biome.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SiteDef {
    /// Box of blocks placed without turning.
    #[schemars(extend("x-ref" = "structures"))]
    pub structure: String,
    /// Lowest corner in world blocks, [x, y, z].
    pub at: [i32; 3],
}

/// Winding paths linking chambers in three dimensions, down without a limit.
/// On land in generator 9, replaces shape.caves.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GalleriesDef<S = StateDef> {
    /// Typical separation of forks horizontally, 72 to 160 blocks.
    pub spacing: i32,
    /// Typical drop on a descending branch, 28 to half the spacing, limited to a one-block grade.
    pub drop: i32,
    /// Depth of the highest junctions below sea level, 20 to 64, limited by the available ramp length.
    pub start: i32,
    /// Height above sea level to aim for. Together with start and 4 blocks of
    /// jitter this must fit into 80% of the spacing. At least 1.
    pub exit_height: i32,
    /// Chance of a ramp to the surface from a top junction.
    pub entrances: f32,
    /// Chance that a branch connects to the next level down.
    pub descent: f32,
    /// Radius free of entrances around the starting coordinates.
    pub clearing: u32,
    /// Horizontal size of habitat patches in blocks.
    pub scale: f32,
    /// How much shorter habitat patches are vertically.
    pub squash: f32,
    /// Depth below sea level where habitat preference reaches its limit.
    pub depth: f32,
    /// Chance of a broken crossing at full depth, rising from zero at sea level.
    #[serde(default)]
    pub rift_chance: f32,
    /// Maximum falls in blocks at full depth and full relief, respectively.
    /// Both must be 1–48, in ascending order, when rifts are enabled.
    #[serde(default)]
    pub rift_depths: [u32; 2],
    /// Chance of a transverse rock arch over a long fissure.
    #[serde(default)]
    pub arch_chance: f32,
    /// Minimum distance in blocks between centers of matching landmarks,
    /// including vertical distance. Zero through 256, zero disables it.
    #[serde(default)]
    pub landmark_spacing: u32,
    /// Depths below sea level where fractured terrain begins and reaches full size.
    /// Opens larger vaults, pillars, cliffs and taller passageways.
    #[serde(default)]
    pub relief_depths: Option<[f32; 2]>,
    /// Chance of a diagonal branch at full relief, from 0 to 1.
    #[serde(default)]
    pub branch_chance: f32,
    /// Independent overlapping distributions. Give at least one habitat.
    pub habitats: Vec<HabitatDef<S>>,
}

/// One underground habitat. Shape blends between junctions.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HabitatDef<S = StateDef> {
    /// When positive, reserve this habitat for isolated rooms. Its share
    /// of junctions is independent of ordinary habitat noise.
    #[serde(default)]
    pub landmark_chance: f32,
    /// Last eligible depth below sea level for a landmark.
    pub max_depth: Option<u32>,
    /// Solid block for clusters of hanging roots in the chamber.
    pub roots: Option<S>,
    /// Added to this habitat's 3D noise everywhere, -1 to 1.
    pub bias: f32,
    /// Extra bias at depth, -1 to 1.
    pub deep: f32,
    /// Typical passage half width, 3 to 7 blocks.
    pub width: f32,
    /// Typical chamber radius, 9 to 20 blocks.
    pub radius: f32,
    /// Typical vaulted ceiling height, 5 to 16 blocks.
    pub height: f32,
    /// Exposed chamber floor.
    pub floor: S,
    /// Apply the planet's strata to this floor as well as its deposits.
    #[serde(default)]
    pub local_floor: bool,
    /// Growth near the waterline or around a dry chamber's center.
    pub fringe: Option<S>,
    /// Chance of growth at each eligible bank position.
    pub fringe_chance: f32,
    /// Growth on any solid floor along passages and on shelves.
    pub plant: Option<S>,
    /// Growth hanging from any solid ceiling above paths.
    pub hanging: Option<S>,
    /// Share of eligible floor and ceiling positions with growth.
    pub chance: f32,
    /// Optional shallow, closed basin.
    pub fluid: Option<S>,
    /// Chance of a basin per chamber.
    pub pool_chance: f32,
    /// Minimum depth below sea level for this habitat to appear.
    #[serde(default)]
    pub min_depth: u32,
    /// Fraction of pools carved as meandering channels instead of lakes.
    #[serde(default)]
    pub channel_chance: f32,
    /// Maximum pool radius in blocks, 2 to 12. A solid rim surrounds the pool.
    pub pool_radius: f32,
    /// Optional patches in the floor. Inherit the local host rock.
    pub deposit: Option<S>,
    /// Chance per eligible four-block square of a seam at sea level and full depth.
    pub richness: [f32; 2],
    /// Minimum distance under sea level for pools and deposits.
    pub below: u32,
}

/// Patches on the inside of dry, carved caves.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CaveCoverDef {
    /// State placed in air just above a cave floor.
    #[serde(default)]
    pub floor: Option<StateDef>,
    /// State just below a cave ceiling. Floor wins in a one-block gap.
    #[serde(default)]
    pub ceiling: Option<StateDef>,
    /// Minimum depth under the surface in blocks.
    pub below: u32,
    /// Scale of patches in blocks.
    pub scale: f32,
    /// Minimum noise value for a patch, from -1 to 1.
    pub threshold: f32,
    /// Chance in an eligible voxel, from 0 to 1.
    pub chance: f32,
}

/// `planets/<name>.json5`: a world the terrain generator builds, and how
/// it looks. A new world starts on the first one loaded, and keeps to it by
/// id.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlanetDef {
    /// An unbounded network of walkable caves on land planets.
    #[serde(default)]
    pub galleries: Option<GalleriesDef>,
    /// Growth on the floors and ceilings of dry land caves.
    #[serde(default)]
    pub cave_cover: Option<CaveCoverDef>,
    /// Fixed structures. Each reserves its entire footprint against random structures.
    #[serde(default)]
    pub sites: Vec<SiteDef>,
    /// Allow this planet's start as a refuge when a player cannot breathe
    /// on their own planet. The first marked planet in load order wins.
    #[serde(default)]
    pub respawn_refuge: bool,
    /// What players see it called. Left out, its id in title case.
    #[serde(default)]
    pub name: Option<String>,
    /// Where it is for ships, and what leaving it takes. Left out, ships
    /// neither leave it nor go there.
    #[serde(default)]
    pub space: Option<SpaceDef>,
    /// The kit a new player starts with here (`kits/`), by id. Left out,
    /// nothing.
    #[serde(default)]
    #[schemars(extend("x-ref" = "kits"))]
    pub kit: Option<String>,
    /// The rules players play by here (`players/`), by id: their health,
    /// reach and the like.
    #[schemars(extend("x-ref" = "players"))]
    pub player: String,
    /// The cracks drawn on a block being mined here (`cracks/`), by id.
    /// Left out, none.
    #[serde(default)]
    #[schemars(extend("x-ref" = "cracks"))]
    pub cracks: Option<String>,
    /// How damaged blocks mend by themselves here. Left out, they don't:
    /// damage lasts until the block breaks.
    #[serde(default)]
    pub mending: Option<MendingDef>,
    /// The gravestone put where a survival player dies here, holding what
    /// they carried: a block with `grave`, by id. Left out, dying keeps
    /// everything.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub grave: Option<String>,
    /// How hard players and dropped items are pulled down here, from 0.1 to
    /// 4. At 0.5 a fall speeds up half as fast and hurts as one of half the
    /// height, and a jump goes about twice as high; at 2, half as high, as
    /// does a swimmer climbing out. Default 1.
    #[serde(default)]
    pub gravity: Option<f32>,
    pub sky: SkyDef,
    /// An optional cycle of equal-length seasons, for planets with days.
    #[serde(default)]
    pub calendar: Option<CalendarDef>,
    /// How it rains here. Left out, it never does.
    #[serde(default)]
    pub weather: Option<WeatherDef>,
    pub ground: GroundDef,
    /// Optional rock formations shared by every biome.
    #[serde(default)]
    pub strata: Option<StrataDef>,
    pub sea: SeaDef,
    pub shape: ShapeDef,
    /// What the generator places in the world, and where: plants on the
    /// ground, trees and the like, each a feature and its placement.
    #[serde(default)]
    pub features: Vec<PlacedFeatureDef>,
    /// Its biomes (`biomes/`), and the climate that picks among them.
    /// Left out, one: the planet's own `ground` and `shape` everywhere.
    #[serde(default)]
    pub biomes: Option<PlanetBiomesDef>,
    /// How the planet's air, temperature, radiation and the like change
    /// survival players' stats: each a stat's change a second, while
    /// where they are (how deep, how much sky they see, the time of day)
    /// is as it says. Left out, nothing.
    #[serde(default)]
    pub atmosphere: Vec<AtmosphereDef>,
    /// The music played here: a track now and then, with silence between.
    /// Left out, none.
    #[serde(default)]
    pub music: Option<MusicDef>,
    /// Background sounds, each looped while its `when` holds for the
    /// player (wind up high, a cave's hush underground), fading in and
    /// out. Left out, none.
    #[serde(default)]
    pub ambience: Vec<AmbienceDef>,
}

/// A planet's `mending`: how a damaged block left alone gets whole again.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MendingDef {
    /// Seconds after its last hit before a block starts to, at least 1. A
    /// tool that takes long between hits, or has to vent, puts it off for
    /// longer, so mining steadily never loses anything.
    pub delay: f32,
    /// Seconds one about to break then takes to be whole. One less damaged
    /// takes as much less.
    pub time: f32,
}

/// One of a planet's `ambience`: a sound looped while the player is
/// where `when` says.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AmbienceDef {
    /// The sound (`sounds/`) it loops: its first file, at its volume.
    #[schemars(extend("x-ref" = "sounds"))]
    pub sound: String,
    /// Where and when it plays, as an atmosphere's `when`. Left out,
    /// anywhere and any time.
    #[serde(default)]
    pub when: AtmosphereWhenDef,
}

/// A planet's `music`: its tracks, and how long the silences between
/// them are.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MusicDef {
    /// Seconds of silence between one track and the next, from the first
    /// to the second, picked at random each time. Default `[120, 360]`.
    #[serde(default = "default_silence")]
    pub silence: [f32; 2],
    /// When a silence ends, choose a track matching both `biomes` and
    /// `when`. If none match, stay quiet.
    pub tracks: Vec<TrackDef>,
}

fn default_silence() -> [f32; 2] {
    [120.0, 360.0]
}

/// One of a planet's music tracks.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TrackDef {
    /// The sound (`sounds/`) it plays: one of its files, at its volume
    /// (and the player's music volume) and its own pitch (the sound's
    /// `pitch` isn't used).
    #[schemars(extend("x-ref" = "sounds"))]
    pub sound: String,
    /// Only start in one of these biomes. Omitted or empty matches
    /// everywhere, even where the player has no biome.
    #[serde(default)]
    #[schemars(extend("x-ref" = "biomes"))]
    pub biomes: Vec<String>,
    /// Additional conditions, as in an atmosphere's `when`. Use low
    /// `sky_light` for underground or a `time` through midnight for night.
    /// Omit for no conditions beyond the biome.
    #[serde(default)]
    pub when: AtmosphereWhenDef,
}

/// A block's or fluid's `contact`: what it does each second to a
/// survival player in it or touching it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ContactDef {
    /// Hold this mod stat at zero throughout contact, even on a brief touch.
    #[serde(default)]
    #[schemars(extend("x-ref" = "stats"))]
    pub empties: Option<String>,
    /// Health it takes each second. Default 0.
    #[serde(default)]
    pub damage: f32,
    /// What everyone is told if it kills them: `{player}` is their name.
    /// Default `"{player} died"`.
    #[serde(default)]
    pub death: Option<String>,
    /// How much each stat changes each second, by stat: a stat a mod
    /// defines (`stats/`), as a reference (`hunger` is this mod's).
    /// Negative drains it. Health is `damage`.
    #[serde(default)]
    #[schemars(extend("x-ref-keys" = "stats"))]
    pub stats: BTreeMap<String, f32>,
}

/// One of a planet's `atmosphere`: a stat that changes while a survival
/// player is where `when` says.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AtmosphereDef {
    /// The stat it changes (`stats/`), as a reference (`air` is this
    /// mod's). Not health: a stat hurts by its `at_none` or `at_most`.
    #[schemars(extend("x-ref" = "stats"))]
    pub stat: String,
    /// How much it changes each second: negative drains it.
    pub rate: f32,
    /// Where it holds; left out, everywhere and always.
    #[serde(default)]
    pub when: AtmosphereWhenDef,
}

/// Where and when an atmosphere effect holds, or a music track or
/// ambience may play: every one given must.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct AtmosphereWhenDef {
    /// With the player's feet at this height or above.
    #[serde(default)]
    pub above: Option<f64>,
    /// With the player's feet below this height: how deep they are.
    #[serde(default)]
    pub below: Option<f64>,
    /// With the sky light where their eyes are (how much of the sky
    /// reaches them, 0 under cover to 15 in the open, whatever the time)
    /// from the first to the second, both included.
    #[serde(default)]
    pub sky_light: Option<[u8; 2]>,
    /// From the first time of day to the second (0 to 1, 0 midnight,
    /// 0.5 noon); the second before the first runs through midnight:
    /// `[0.75, 0.25]` is the night.
    #[serde(default)]
    pub time: Option<[f64; 2]>,
    /// With it raining this hard on the planet, wherever they are, from
    /// the first to the second (0 dry, 1 the hardest), both included:
    /// `[0, 0]` is dry weather, `[0.01, 1]` any rain.
    #[serde(default)]
    pub rain: Option<[f32; 2]>,
    /// With their eyes in a fluid (true), or out of any (false).
    #[serde(default)]
    pub submerged: Option<bool>,
}

/// One of a planet's `features`: what it places and where.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlacedFeatureDef {
    /// A feature's id (`features/`), or for a `cells` or `surface` placement
    /// a list of features to choose among, by which trees grow there.
    #[schemars(extend("x-ref" = "features"))]
    pub feature: FeatureChoiceDef,
    pub placement: PlacementDef,
}

/// What a placement places: one feature, or one of several, each where
/// the pick of a `cells` placement's trees is within its range.
#[derive(Debug, Clone, PartialEq)]
pub enum FeatureChoiceDef {
    One(String),
    Choices(Vec<GrowDef>),
}

/// Where a planet places a feature.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PlacementDef {
    /// On top of the ground, in a share of its columns: a `block`
    /// feature (the cover of tufts on grass), or one of a list by the
    /// trees that grow there.
    Surface(SurfaceDef),
    /// One in each cell of a grid, where noise says so: trees.
    Cells(CellsDef),
    /// At most one in each cell of a grid, by a chance, standing on the
    /// ground: `structure` features.
    Structures(StructuresPlacementDef),
    /// Within a range of depths under the ground, a number in each cell
    /// of a grid: `vein` features.
    Depth(DepthPlacementDef),
    /// A number in each cell of a grid, sunk into the ground's top or
    /// within a range of depths under it: `pool` features.
    Pools(PoolsPlacementDef),
    /// A number in each cell of a grid, standing on the ground: `rock`
    /// features.
    Rocks(RocksPlacementDef),
}

/// A `rocks` placement: the world is split into square columns of
/// cells, each with `count` of the feature, standing on the ground.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RocksPlacementDef {
    /// The cells' size, in blocks across: 16 to 1024.
    pub cell: u32,
    /// How many in each cell, 0 to 16: the whole number in every one,
    /// and one more in a share of them, the fraction.
    pub count: f32,
    /// None within this many blocks of the origin or player start,
    /// sideways. From 0 to 4096. Left out or 0 skips the clearing.
    #[serde(default)]
    pub clearing: u32,
}

/// A `pools` placement: the world is split into square columns of
/// cells, each with `count` of the feature, sunk into the top of the
/// ground, or with `depth` that far under it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PoolsPlacementDef {
    /// How far under the top of the ground its middle is, in blocks, from
    /// the first to the second: a pocket in the ground, closed over.
    /// Left out, it's a pool sunk into the top, open to the sky. At most
    /// 4096.
    #[serde(default)]
    pub depth: Option<[u32; 2]>,
    /// The cells' size, in blocks across: 16 to 1024.
    pub cell: u32,
    /// How many in each cell, 0 to 16: the whole number in every one,
    /// and one more in a share of them, the fraction.
    pub count: f32,
    /// None within this many blocks of the origin or player start,
    /// sideways. From 0 to 4096. Left out or 0 skips the clearing.
    #[serde(default)]
    pub clearing: u32,
}

/// A `depth` placement: the world is split into square columns of
/// cells, each with `count` of the feature, at depths under the ground
/// from `depth[0]` to `depth[1]`.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DepthPlacementDef {
    /// Measure depth below sea level and repeat this band indefinitely below it.
    /// Each band rolls fresh veins. Use a band at least 16 blocks tall.
    #[serde(default)]
    pub repeat_below: bool,
    /// Keep each block inside the depth range and, for a biome placement,
    /// in that biome. By default these limits apply only to the start.
    #[serde(default)]
    pub contained: bool,
    /// How far under the top of the ground, in blocks, from the first to
    /// the second: 0 is the top's own voxel. At most 4096.
    pub depth: [u32; 2],
    /// The cells' size, in blocks across: 4 to 256.
    pub cell: u32,
    /// How many in each cell, 0 to 64: the whole number in every one,
    /// and one more in a share of them, the fraction.
    pub count: f32,
}

/// A `structures` placement: the world is split into square cells, each
/// with at most one structure, wholly inside it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StructuresPlacementDef {
    /// The cells' size, in blocks: at least the widest structure.
    pub cell: u32,
    /// The chance a cell has one, 0 to 1.
    pub chance: f32,
}

/// A `surface` placement.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SurfaceDef {
    /// First world generator that scatters this cover. Omit for all worlds.
    #[serde(default)]
    pub since_generator: u32,
    /// The share of the top's columns it's placed on, 0 to 1, to a
    /// thousandth.
    pub chance: f32,
}

/// A planet's sky, and its days.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SkyDef {
    /// Seconds from one midnight to the next. None: the time stays at
    /// `start`, and so does the sky.
    #[serde(default)]
    pub day: Option<f64>,
    /// The time of day a new world starts at: 0 is midnight, 0.25
    /// sunrise, 0.5 noon and 0.75 sunset.
    #[serde(default)]
    pub start: f64,
    /// The sky's colors through the day, blended between, in order of
    /// `time`.
    pub colors: Vec<SkyColorDef>,
    /// The planet's star, crossing the sky with the time of day: rising
    /// in the east (+X) at 0.25, highest at noon and setting in the west
    /// at 0.75. None: no star is drawn.
    #[serde(default)]
    pub star: Option<SkyBodyDef>,
    /// The planet's moons, each going round the sky at its own pace.
    #[serde(default)]
    pub moons: Vec<MoonDef>,
    /// Stars, turning with the sky and showing as it darkens. None: no
    /// stars.
    #[serde(default)]
    pub stars: Option<StarsDef>,
    /// How far south (+Z) of overhead the star, moons and stars pass at
    /// their highest, in degrees, 0 to 80.
    #[serde(default)]
    pub tilt: f64,
    /// The world's other planets as they're seen from this one: each a
    /// disc going round the sky as a moon does, lit by the star from
    /// where it is (a crescent near the star, full opposite it), behind
    /// the moons and the star.
    #[serde(default)]
    pub planets: Vec<SkyPlanetDef>,
}

/// `systems/<name>.json5`: a star and the orbits round it, which the pause
/// menu shows as a chart while the player's on one of its planets.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct SystemDef {
    /// The star's color, as `#rrggbb`.
    pub star: String,
    /// The orbits, the nearest the star first: 1 to 12.
    pub orbits: Vec<OrbitDef>,
}

/// `themes/<name>.json5`: the interface's colours, each as `#rrggbb`. The
/// menus and the HUD are drawn in the first theme loaded; a mod changes
/// another's with a patch.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ThemeDef {
    /// Behind everything in a menu and on the HUD, and the space behind the
    /// star chart.
    pub panel: String,
    /// What stands out from a panel: slots and buttons.
    pub raised: String,
    /// What's sunk into one: text fields, and the world behind a menu.
    pub sunk: String,
    /// Behind what's picked: a row of a list, the slot in hand.
    pub picked: String,
    /// The lines around panels.
    pub line: String,
    /// Fainter lines, in a panel: around slots, and the star chart's orbits.
    pub faint_line: String,
    /// Words, and the line around what the pointer's on.
    pub text: String,
    /// Words that matter less.
    pub faint_text: String,
    /// The line around what's picked, and the button a menu is mostly for.
    pub accent: String,
    /// What's done, or there's enough of.
    pub good: String,
    /// What there will be enough of, once more is made, or what's worth a
    /// second look.
    pub partly: String,
    /// What's missing, or was refused.
    pub bad: String,
    /// Bars of stored energy.
    pub energy: String,
    /// Bars of burning fuel.
    pub fire: String,
    /// The bar of the player's health.
    pub health: String,
    /// The markers of the player's gravestones.
    pub grave: String,
    /// The colours a waypoint may have, 1 to 10. Waypoints are saved with
    /// their colour's place here, so add new ones at the end.
    pub waypoints: Vec<String>,
}

/// An orbit round a system's star, and what's on it.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct OrbitDef {
    /// The planet on it (`planets/`), by id. None yet: the chart shows
    /// somewhere nobody's been.
    #[serde(default)]
    #[schemars(extend("x-ref" = "planets"))]
    pub planet: Option<String>,
    /// How far round the star it's drawn, 0 to 1 clockwise from the right:
    /// 0.25 is below the star, 0.5 left of it.
    pub at: f64,
    /// How big it's drawn, 0.5 to 2: 1 by default.
    #[serde(default = "usual_size")]
    pub size: f64,
}

fn usual_size() -> f64 {
    1.0
}

/// Another planet in the sky.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SkyPlanetDef {
    /// Which planet it is, by id: another of the loaded mods' planets.
    #[schemars(extend("x-ref" = "planets"))]
    pub planet: String,
    /// Its color, as `#rrggbb`.
    pub color: String,
    /// How wide it looks, in degrees across, more than 0 and at most 60.
    pub size: f64,
    /// How many of this planet's days it takes to go round the sky once,
    /// at least 0.1, as a moon's `period`.
    pub period: f64,
    /// Where it is on its way round when the world's time is 0, as a
    /// moon's `phase`, 0 to 1.
    #[serde(default)]
    pub phase: f64,
    /// Whether the star lights it, so it shows a phase: true by default.
    /// False: it shines whole, as a moon is drawn.
    #[serde(default = "lit_by_default")]
    pub lit: bool,
}

fn lit_by_default() -> bool {
    true
}

/// Something round in the sky: a star or a moon, drawn as a disc.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SkyBodyDef {
    /// Its color, as `#rrggbb`.
    pub color: String,
    /// How wide it looks, in degrees across, more than 0 and at most 60.
    pub size: f64,
}

/// A moon in the sky.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MoonDef {
    /// Its color, as `#rrggbb`.
    pub color: String,
    /// How wide it looks, in degrees across, more than 0 and at most 60.
    pub size: f64,
    /// How many of the planet's days it takes to go round the sky once,
    /// at least 0.1: a little more than 1 falls behind the star day by
    /// day. With no `day`, the moon stays where `phase` puts it.
    pub period: f64,
    /// Where it is on its way round when the world's time is 0, as a
    /// time of day would put the star (0.5 highest), 0 to 1.
    #[serde(default)]
    pub phase: f64,
}

/// The stars in the night sky: points scattered over it the same way
/// every time, turning with it once a day.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StarsDef {
    /// How many, 1 to 10000.
    pub count: u32,
    /// Their color at their brightest, as `#rrggbb`.
    pub color: String,
    /// How wide the biggest look, in degrees across, more than 0 and at
    /// most 2; the rest are as small as half that.
    pub size: f64,
}

/// The sky at one time of day.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SkyColorDef {
    /// 0 to 1, as for `start`.
    pub time: f64,
    /// The sky's color, as `#rrggbb`: the clear color, which the fog in
    /// the distance fades into.
    pub color: String,
    /// Sky light's color at full strength, as `#rrggbb`: white lights
    /// the world as its textures are, darker colors dim it.
    pub light: String,
}

/// A planet's weather: dry spells and rain, one after the other, each as
/// long as a time picked between its two, and rain as hard as a strength
/// picked between `strength`'s two.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WeatherDef {
    /// The fluid block rain is.
    pub fluid: StateDef,
    /// How much of it lands on each column under open sky in the
    /// heaviest rain (strength 1), in blocks a second, more than 0 and
    /// at most 0.1.
    pub rate: f64,
    /// How long a dry spell lasts, in seconds: from the first to the
    /// second, each at least 1.
    pub dry: [f64; 2],
    /// How long a rain lasts, in seconds, likewise.
    pub wet: [f64; 2],
    /// How hard a rain falls, from the first to the second, each more
    /// than 0 and at most 1.
    pub strength: [f64; 2],
    /// How much the heaviest rain darkens and greys the sky and its
    /// light, 0 (not at all) to 1.
    #[serde(default)]
    pub gloom: f64,
    /// The sound (`sounds/`) of the rain, looped while it rains, louder
    /// the harder it rains and quieter under cover. Left out, rain is
    /// silent.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub sound: Option<String>,
    /// The puddles rain leaves on level ground. Left out, it leaves none.
    #[serde(default)]
    pub puddles: Option<PuddlesDef>,
    /// How rain gathers in hollows. Left out, it doesn't.
    #[serde(default)]
    pub hollows: Option<HollowsDef>,
    /// How the rain looks falling.
    #[serde(default)]
    pub look: RainLookDef,
    /// Other forms of this same precipitation. Each has its own command name.
    #[serde(default)]
    pub variants: Vec<PrecipitationDef>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CalendarDef {
    /// Whole local days in every season, at least one.
    pub days: u16,
    /// In order, from the first day of a new world. Repeats each year.
    pub seasons: Vec<SeasonDef>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SeasonDef {
    /// Unique single word shown on the HUD and used by the time command.
    pub name: String,
    /// Ambient temperature in Celsius for scripts, if supplied.
    #[serde(default)]
    pub temperature: Option<f32>,
    /// Clear sky colour at full daylight (#rrggbb).
    pub sky: String,
    /// Daylight tint for the landscape (#rrggbb).
    pub light: String,
    /// Choices for the next wet spell. Repeat a name for greater odds.
    /// Leave empty to use regular rain on a wet planet.
    #[serde(default)]
    pub precipitation: Vec<String>,
    /// Override the range of clear spell lengths in seconds.
    #[serde(default)]
    pub dry: Option<[f64; 2]>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PrecipitationDef {
    /// Unique word for the weather command, other than rain or clear.
    pub name: String,
    /// The falling particles.
    pub look: RainLookDef,
    /// Horizontal wind [x, z] in blocks per second, each from -30 to 30.
    pub wind: [f32; 2],
    /// Side-to-side flutter in blocks per second, 0 to 5.
    pub drift: f32,
    /// How overcast the sky becomes at full strength, 0 to 1.
    pub gloom: f32,
    /// Tint at full strength, applied to overcast sky and light (#rrggbb).
    pub tint: String,
    /// Fraction of the normal rain loop heard, 0 to 1.
    pub rain_volume: f32,
    /// Additional loop at full strength, also quieter under cover.
    #[serde(default)]
    #[schemars(extend("x-ref" = "sounds"))]
    pub sound: Option<String>,
}

/// The puddles rain leaves on level ground: patches a film deep, which
/// spread as it rains and shrink as they dry, the same ones each time.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PuddlesDef {
    /// How much of the level ground is under them at the most, more than 0
    /// to 1.
    pub cover: f64,
    /// How much rain it takes to cover that much, in blocks deep, 0.001 to
    /// 10. It dries again at the fluid's `evaporation`.
    pub after: f64,
    /// About how far apart they are, in blocks, 2 to 64.
    pub spacing: f64,
}

/// How rain gathers in hollows: dips walled in all round by whole blocks.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HollowsDef {
    /// How deep rain fills one, in blocks: at least the fluid's `film`, at
    /// most 1. A deeper one is only filled this far.
    pub depth: f64,
    /// The most blocks its floor may have, 1 to 256 (64 is 8 by 8, say): a
    /// dip with more is open ground.
    pub floor: usize,
}

/// How a planet's rain looks: streaks that fall around the camera.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct RainLookDef {
    /// A streak's colour in full daylight, as `#rrggbb`. Default a pale
    /// tint of the `fluid`'s `view` colour.
    pub color: Option<String>,
    /// How solid a streak is, 0 (not there) to 1. Default 0.55.
    pub opacity: f64,
    /// How fast they fall, in blocks a second, 0.1 to 60. Default 22.
    pub speed: f64,
    /// How wide and how long a streak is, in blocks: 0.005 to 1, and 0.005
    /// to 4. Default `[0.03, 0.7]`.
    pub size: [f64; 2],
    /// How many fall around the camera in the heaviest rain, 0 to 2000.
    /// Default 700.
    pub count: usize,
}

impl Default for RainLookDef {
    fn default() -> Self {
        Self {
            color: None,
            opacity: 0.55,
            speed: 22.0,
            size: [0.03, 0.7],
            count: 700,
        }
    }
}

/// Regional rock types with smaller three-dimensional formations.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StrataDef {
    /// Material property shared by the ground rock and the other listed blocks.
    pub property: String,
    /// Other natural blocks that take the local material (such as loose stones).
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub blocks: Vec<String>,
    /// Horizontal scale of deposits in blocks.
    pub scale: f32,
    /// How much flatter than wide formations are. One gives equal scales.
    pub squash: f32,
    /// Number of noise octaves.
    pub octaves: u32,
    /// Horizontal scale of the broad geological regions in blocks.
    pub region_scale: f32,
    /// Strength of secondary deposits relative to regional rock.
    pub deposit_weight: f32,
    /// Strength of local rock at full depth. Omit to keep deposit_weight throughout.
    pub deep_deposit_weight: Option<f32>,
    /// Extra strength of the strongest local deposits (cubic weight).
    pub intrusion_weight: f32,
    /// Blocks below sea level where the deep preference reaches full strength.
    pub depth: f32,
    /// Rock types and their terrain preferences.
    pub materials: Vec<RockRegionDef>,
}

/// Additive weights for one rock. Negative weights discourage it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RockRegionDef {
    /// Material of this rock.
    #[schemars(extend("x-ref" = "materials"))]
    pub material: String,
    /// Baseline preference everywhere.
    #[serde(default)]
    pub bias: f32,
    /// Continentalness, from -1 at sea to 1 inland.
    #[serde(default)]
    pub inland: f32,
    /// Erosion, from -1 in rough land to 1 in worn land.
    #[serde(default)]
    pub erosion: f32,
    /// Mountain potential after erosion, from 0 to 1.
    #[serde(default)]
    pub rugged: f32,
    /// Proximity to river channels, from 0 to 1.
    #[serde(default)]
    pub river: f32,
    /// Preference deep below sea level, from zero at sea level.
    #[serde(default)]
    pub deep: f32,
}

/// What a planet's ground is made of, from the top down.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GroundDef {
    /// The top, where it's above the sea and not bare rock.
    pub top: StateDef,
    /// Under the top.
    pub soil: StateDef,
    /// How many blocks of soil are under the top.
    pub depth: u32,
    /// Everything deeper, and bare rock: peaks and cliffs.
    pub rock: StateDef,
    /// The top and the soil at the sea's edge and under it.
    pub shore: StateDef,
    /// Patches of a second sediment below the waterline.
    pub bed_patches: Option<BedPatchesDef>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BedPatchesDef<S = StateDef> {
    /// Follows local strata when listed there.
    pub sediment: S,
    /// Typical patch scale in blocks.
    pub scale: f32,
    /// Noise threshold from -1 to 1. Higher gives less sediment.
    pub threshold: f32,
}

/// A planet's `biomes`: the climate that picks among them, and which it
/// has. Each column is the biome whose place in the climate is nearest
/// its own, and its land blends between the biomes near it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlanetBiomesDef {
    /// The planet's own climate, as noises by any names it likes
    /// (`warmth`, `damp`), each -1 to 1 across the land. Biomes place
    /// themselves in these and in the land's own two: `inland` (how far
    /// inland and high the land is overall, the `continents` noise) and
    /// `smooth` (how worn smooth it is, the `erosion` noise).
    #[serde(default)]
    pub climate: BTreeMap<String, ClimateNoiseDef>,
    /// Choose biomes after shaping the terrain, ignoring biome land modifiers.
    /// Omit to use climate alone and let biomes shape the land.
    #[serde(default)]
    pub regions: Option<RegionsDef>,
    /// How much further off in the climate than the nearest biome another
    /// may be and still shape the land: wider for slower changes across
    /// borders. More than 0, at most 4.
    pub blend: f32,
    /// The biomes, by id; where two are as near, the first listed wins.
    #[schemars(extend("x-ref" = "biomes"))]
    pub list: Vec<String>,
}

/// How biomes compete for space on a planet.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RegionsDef {
    /// Spacing of the region noise in blocks. Larger values give longer crossings.
    pub scale: f32,
    /// How far the noise bends borders in blocks, from zero to the scale.
    pub warp: f32,
    /// Penalty for being outside a biome's preferred climate. Zero ignores climate.
    pub climate_weight: f32,
    /// Blocks of elevation outside a preferred range per unit of climate distance.
    pub elevation_scale: f32,
    /// Width of the score band where neighboring ground and plants mix.
    /// Zero gives a sharp border. At most the planet's blend.
    pub transition: f32,
    /// Added to each named biome's score. Positive makes it more common.
    #[serde(default)]
    #[schemars(extend("x-ref-keys" = "biomes"))]
    pub bias: BTreeMap<String, f32>,
}

/// One of a planet's climate noises.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClimateNoiseDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
}

/// `biomes/<name>.json5`: a kind of land a planet's climate picks, with
/// its own ground and shape. A planet lists the biomes it has.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BiomeDef {
    /// The name shown on arrival and beside coordinates. Defaults to the title of the id.
    #[serde(default)]
    pub name: Option<String>,
    /// Where it is in the climate: for each of the planet's climate
    /// noises (or the land's `inland` and `smooth`), the range from the
    /// first to the second (-1 to 1) it's in. Left out, the biome is
    /// anywhere along that one.
    #[serde(default)]
    pub climate: BTreeMap<String, [f32; 2]>,
    /// Its ground, where it differs from the planet's: any left out are
    /// the planet's. The rock under it all is always the planet's.
    #[serde(default)]
    pub ground: BiomeGroundDef,
    /// How it changes the shape of the planet's `land`, blended with the
    /// biomes near it so there's no step at its edge.
    #[serde(default)]
    pub land: BiomeLandDef,
    /// What the generator places in it, beside what its planet places
    /// everywhere: plants, trees, veins, pools, rocks and structures,
    /// as a planet's `features` are written.
    #[serde(default)]
    pub features: Vec<PlacedFeatureDef>,
}

/// A biome's ground: each left out is the planet's.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct BiomeGroundDef {
    /// The top, where it's above the sea and not bare rock.
    #[serde(default)]
    pub top: Option<StateDef>,
    /// Under the top.
    #[serde(default)]
    pub soil: Option<StateDef>,
    /// How many blocks of soil are under the top.
    #[serde(default)]
    pub depth: Option<u32>,
    /// The top and the soil at the sea's edge and under it.
    #[serde(default)]
    pub shore: Option<StateDef>,
    /// Underwater bed in place of this biome's shore, between patches.
    pub bed: Option<StateDef>,
}

/// How a biome changes the planet's `land`.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BiomeLandDef {
    /// Blocks added to the land's height. Default 0.
    #[serde(default)]
    pub height: f32,
    /// What the hills' height is multiplied by, 0 to 16. Default 1.
    #[serde(default = "default_one")]
    pub hills: f32,
    /// What the land's ruggedness (how much of the peaks, overhangs and
    /// cliffs show) is multiplied by, 0 to 16, the result kept within 0
    /// to 1. Default 1.
    #[serde(default = "default_one")]
    pub rugged: f32,
    /// The planet's rivers here, 0 to 16: under 1 they cut that share
    /// of the way down (0, none); over 1 they're that many times as wide,
    /// banks and all. Default 1.
    #[serde(default = "default_one")]
    pub rivers: f32,
    /// The planet's plateaus here, 0 to 16: under 1 they rise that share
    /// of the way (0, none); over 1 there are more and wider ones, sides
    /// and all. Default 1.
    #[serde(default = "default_one")]
    pub plateaus: f32,
}

impl Default for BiomeLandDef {
    fn default() -> Self {
        Self {
            height: 0.0,
            hills: 1.0,
            rugged: 1.0,
            rivers: 1.0,
            plateaus: 1.0,
        }
    }
}

/// A planet's seas: the hollows below a level, filled.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SeaDef {
    /// The fluid block that fills them.
    pub fluid: StateDef,
    /// The sea's surface is the top of the voxels just under this height.
    pub level: i32,
    /// How many columns of sea the world is taken to have: what the sea
    /// gives (to a cut, a pump) or takes in moves its level by that much
    /// spread over this many columns.
    pub area: u64,
    /// How full the voxels at its surface are, in blocks: more than 0, up
    /// to 1. 0.875 leaves its shores standing an eighth of a block out of
    /// it. Left out, 1: full to the brim.
    #[serde(default)]
    pub fill: Option<f32>,
}

/// The shape of a planet's land, by the generator that makes it
/// (`type`): where the ground is solid.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ShapeDef {
    /// Land on a surface: the height of the ground in each column, from
    /// noise mapped through splines, with overhangs and sheer cliffs
    /// where it's rugged.
    Land(Box<LandDef>),
    /// Masses of land in three dimensions: solid where 3D noise and a
    /// curve by height say so, thinning out upwards into floating masses
    /// and arches.
    Masses(MassesDef),
}

/// A level patch joined smoothly to the surrounding relief.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ShelfDef {
    /// Centre [x, z] in world blocks.
    pub at: [i32; 2],
    /// Surface height at the centre, before caves and features.
    pub height: f32,
    /// Radius of the level centre and width of the transition, in blocks.
    pub area: RingDef,
}

/// A `land` shape: the height of the ground in each column, from noise
/// mapped through splines, and where it's rugged 3D noise around it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LandDef {
    /// Local height constraints, applied in order after erosion and terracing.
    #[serde(default)]
    pub shelves: Vec<ShelfDef>,
    /// The ground's height where all the noise is 0.
    pub height: f32,
    /// Small rolling hills, everywhere.
    pub hills: HillsDef,
    /// The largest noise: how high the land is overall, lowlands to
    /// plateaus.
    pub continents: ContinentsDef,
    /// How rugged the land is: smooth to mountainous.
    pub erosion: ErosionDef,
    /// Ridged noise: sharp crests, and valleys between.
    pub peaks: PeaksDef,
    /// Ground this far above `height` and higher is bare rock.
    pub rock_line: i32,
    /// Ground this steep, in blocks up a block across, is a cliff: bare
    /// rock.
    pub cliff: f32,
    /// Around the origin the land is the hills alone, fading into the
    /// whole shape. None: shaped everywhere.
    #[serde(default)]
    pub calm: Option<RingDef>,
    /// 3D noise around the surface where the land is rugged, which
    /// carves overhangs and ledges. None: none.
    #[serde(default)]
    pub overhangs: Option<OverhangsDef>,
    /// Steps in the land where it's rugged: flat ledges and sheer cliffs
    /// between them. None: none.
    #[serde(default)]
    pub cliffs: Option<CliffsDef>,
    /// Caves under the surface: winding tunnels, and caverns deeper
    /// down. None: none.
    #[serde(default)]
    pub caves: Option<CavesDef>,
    /// Winding rivers cut down through the lower land, in valleys that
    /// fade out as the land rises. None: none.
    #[serde(default)]
    pub rivers: Option<RiversDef>,
    /// Flat-topped plateaus standing out of the land, with steep sides.
    /// None: none.
    #[serde(default)]
    pub plateaus: Option<PlateausDef>,
}

/// A `land` shape's rivers: channels where a noise is near 0, their beds
/// at a height (below the sea's level, they fill with the sea's fluid),
/// with banks rising to the land either side.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RiversDef {
    /// The size of the noise's largest features, in blocks sideways:
    /// how far apart the rivers are and how they wind.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// How near 0 the noise (-1 to 1) is along a river's bed: wider
    /// rivers for more. More than 0, at most 1.
    pub width: f32,
    /// How much further from 0 its banks rise to the land, in the noise:
    /// wider valleys for more. More than 0, at most 1.
    pub banks: f32,
    /// The height of the rivers' beds, in blocks: put it under the sea's
    /// level for rivers of the sea's fluid.
    pub bed: f32,
    /// Land up to this many blocks over the bed is cut down to it;
    /// higher, a valley up to this deep is cut, shallowing to nothing
    /// where the land is three times this over the bed: rivers run
    /// through lowlands and plains, and climb out into valleys in the
    /// hills. More than 0.
    pub reach: f32,
}

/// A `land` shape's plateaus: where a noise is high, the land is raised
/// to a flat top, its sides climbing steeply.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlateausDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// Over this the noise (-1 to 1) starts to raise the land.
    pub threshold: f32,
    /// How far over `threshold` the noise is where the land reaches the
    /// top: smaller for steeper sides. More than 0.
    pub edge: f32,
    /// The plateaus' tops, in blocks over the shape's `height`: more
    /// than 0. Land already higher is left as it is.
    pub height: f32,
}

/// A `land` shape's caves, carved from 3D noise under the surface. Above
/// the sea's level they're dry; below it, flooded where they're under the
/// sea and dry under land, never meeting.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CavesDef {
    /// How far under the surface caves reach, in blocks.
    pub depth: u32,
    /// Winding tunnels, where two noises are both near 0. None: none.
    #[serde(default)]
    pub tunnels: Option<TunnelsDef>,
    /// Large caverns, where a noise is high, deeper down. None: none.
    #[serde(default)]
    pub caverns: Option<CavernsDef>,
}

/// A `land` shape's tunnels: carved where two 3D noises of this size are
/// both within `width` of 0.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TunnelsDef {
    /// The size of the noises' largest features, in blocks sideways.
    pub scale: f32,
    /// How much smaller their features are upwards than sideways.
    pub squash: f32,
    /// The noises' layers, each with detail half the size of the last.
    pub octaves: u32,
    /// How near 0 both noises (-1 to 1) are where a tunnel is: wider
    /// tunnels for more, 0 to 1.
    pub width: f32,
}

/// A `land` shape's caverns: carved where a 3D noise (-1 to 1) is over
/// `threshold`, from `below` blocks under the surface down.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CavernsDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// How much smaller its features are upwards than sideways.
    pub squash: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// Over this the noise is a cavern: nearer 1 for fewer, -1 to 1.
    pub threshold: f32,
    /// How far under the surface caverns start, fading in over 16 blocks.
    pub below: u32,
}

/// A `land` shape's overhangs: 3D noise moving the ground in or out by
/// up to `depth` blocks, as much as the land is rugged (its erosion's
/// ruggedness times its continents' mountains).
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OverhangsDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// How much smaller the noise's features are upwards than sideways:
    /// more than 1 lays them flat, into ledges and overhangs.
    pub squash: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// The furthest the noise moves the ground in or out, in blocks, where
    /// the land is at its most rugged.
    pub depth: f32,
}

/// A `land` shape's cliffs: where it's rugged, its height climbs in steps
/// `step` blocks tall, each a flat ledge then a cliff.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CliffsDef {
    /// How tall each step is, in blocks.
    pub step: f32,
    /// The share of each step's climb that's ledge, 0 to under 1: the rest
    /// is the cliff, so near 1 makes cliffs sheer.
    pub ledge: f32,
    /// The size of the noise that moves the steps up and down, in blocks
    /// sideways, so they don't all line up at the same heights.
    pub scale: f32,
}

/// A `masses` shape: solid where 3D noise (-1 to 1) plus a curve by height
/// is above 0.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MassesDef {
    /// The height trees' kinds are picked from (see a `cells`
    /// placement's `kinds.altitude`).
    pub height: f32,
    pub noise: MassesNoiseDef,
    /// Height to what's added to the noise: more than 1 is solid
    /// whatever the noise, less than -1 air. The first knot's `y` is more
    /// than 1 and the last's less than -1, each with a slope of 0 or less,
    /// so the land is solid all the way down and air all the way up.
    pub density: Vec<KnotDef>,
}

/// A `masses` shape's 3D noise.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MassesNoiseDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// How much smaller its features are upwards than sideways.
    pub squash: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
}

/// A point a spline passes through: `[x, y, slope]`.
pub type KnotDef = [f32; 3];

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HillsDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// How far they move the ground up or down at the noise's extremes.
    pub height: f32,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ContinentsDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// The noise (-1 to 1) to the land's height, from the shape's.
    pub height: Vec<KnotDef>,
    /// The noise to how big mountains get there, 0 to 1.
    pub mountains: Vec<KnotDef>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ErosionDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// The noise (-1 to 1) to how rugged the land is, 0 (worn smooth) to 1.
    pub ruggedness: Vec<KnotDef>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PeaksDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// The ridges (0 in valleys, 1 on crests) to height, where the land is
    /// at its most rugged and mountainous.
    pub height: Vec<KnotDef>,
}

/// A circle `radius` blocks across from its middle, and an edge `edge`
/// blocks wide around it that eases out.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RingDef {
    pub radius: f32,
    pub edge: f32,
}

/// Where a planet's trees grow, and which.
///
/// The world is split into square cells, each growing at most one tree,
/// with a chance from the forest noise. Which tree it is comes from the
/// kinds noise plus how high the ground is.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CellsDef {
    /// The cells' size, in blocks.
    pub cell: u32,
    pub forests: ForestsDef,
    /// Around where players start, no tree grows. None: no clearing.
    #[serde(default)]
    pub clearing: Option<RingDef>,
    pub kinds: KindsDef,
    /// One tree in this many is any of the features, so forests aren't
    /// all one kind. 0: none.
    #[serde(default)]
    pub strays: u32,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ForestsDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    /// The noise (-1 to 1) to the chance a cell grows a tree, 0 to 1.
    pub chance: Vec<KnotDef>,
}

/// The pick that chooses a tree: the noise (-1 to 1), plus 1 for each
/// `altitude` blocks the ground is above the shape's height.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct KindsDef {
    /// The size of the noise's largest features, in blocks sideways.
    pub scale: f32,
    /// The noise's layers, each with detail half the size of the last.
    pub octaves: u32,
    pub altitude: f32,
}

/// A feature that goes where the trees' pick is from `from` (included) to
/// `to`: one of the trees, or of what lies on the ground among them.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GrowDef {
    /// A tree feature in a `cells` placement, a `block` one in a `surface`.
    #[schemars(extend("x-ref" = "features"))]
    pub feature: String,
    #[serde(default)]
    pub from: Option<f32>,
    #[serde(default)]
    pub to: Option<f32>,
}

/// `features/<name>.json5`: something the terrain generator puts in the
/// world, which planets name.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum FeatureDef {
    Tree(TreeDef),
    /// One block: what a `surface` placement puts on the ground.
    Block(BlockFeatureDef),
    Structure(StructureFeatureDef),
    Vein(VeinDef),
    Pool(PoolDef),
    Rock(RockDef),
}

/// A feature that is one block.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BlockFeatureDef {
    #[schemars(extend("x-ref" = "blocks"))]
    pub block: String,
    /// The values of the properties it doesn't leave at their defaults. A
    /// material property's value is a material id, which a reference in
    /// the same mod can leave the mod out of.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    /// The properties that take any of their values, each as likely, at
    /// random wherever it's placed: the way a flower faces.
    #[serde(default)]
    pub random: Vec<String>,
}

/// A feature that stands a formation of one block (rock) on the ground:
/// a boulder, an outcrop, a spire or an arch, each its own size and
/// roughened by noise. A `rocks` placement places it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RockDef {
    /// The block it's made of.
    pub block: StateDef,
    pub form: RockFormDef,
    /// How wide, in blocks: a boulder's or an outcrop's lumps' reach
    /// sideways, a spire or column at its foot, an arch's thickness. From the
    /// first to the second, 1 to 8.
    pub size: [u32; 2],
    /// How tall, in blocks: from the first to the second, 1 to 24.
    pub height: [u32; 2],
    /// How much noise roughens its surface: 0 (smooth) to 1. Left out,
    /// 0.3.
    #[serde(default)]
    pub rough: Option<f32>,
}

/// A rock formation's form.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RockFormDef {
    /// A squashed lump, sunk a little into the ground.
    Boulder,
    /// A ridge of lumps in a line, tallest in the middle.
    Outcrop,
    /// A column narrowing to its top, leaning a little.
    Spire,
    /// A broad, flat-topped pillar with a flared foot.
    Column,
    /// Two legs and the half ring joining them over an opening.
    Arch,
}

/// A feature that puts a body of a fluid in the ground, still, its open
/// sides closed with a block: a pool sunk into the top, or a pocket
/// under it. A `pools` placement places it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PoolDef {
    /// The fluid it holds: a fluid block.
    pub fluid: StateDef,
    /// How far each of its lobes reaches sideways from its middle, in
    /// blocks: from the first to the second, 1 to 8.
    pub size: [u32; 2],
    /// How deep each lobe is, in blocks: from the first to the second, 1
    /// to 8.
    pub depth: [u32; 2],
    /// How many lobes, overlapping, it's made of: from the first to the
    /// second, 1 to 6. Left out, 1 to 3.
    #[serde(default)]
    pub lobes: Option<[u32; 2]>,
    /// How many blocks of air a pocket under the ground keeps over its
    /// fluid: from the first to the second, 0 to 8. Left out, none. A
    /// pool sunk into the top is open above.
    #[serde(default)]
    pub gap: Option<[u32; 2]>,
    /// How full the voxels at its surface start, in blocks: more than 0,
    /// up to 1. 0.875 leaves its banks standing an eighth of a block out
    /// of it. Left out, 1: full to the brim.
    #[serde(default)]
    pub fill: Option<f32>,
    /// What closes its sides and floor where the ground beside it isn't
    /// solid (a cave, air on a slope, other fluid): a block that isn't a
    /// fluid or air.
    pub rim: StateDef,
}

/// A feature that puts a cluster of one block in the ground, in place
/// of what it's made of: an ore in rock. A `depth` placement places it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VeinDef {
    /// The block it's made of.
    pub block: StateDef,
    /// How many blocks each one has: from the first to the second, 1 to
    /// 64.
    pub size: [u32; 2],
    /// The blocks it replaces, a matcher: it goes nowhere else. Not air
    /// or a fluid.
    #[schemars(extend("x-ref" = "blocks"))]
    pub replaces: MatcherDef,
}

/// A feature that places a structure (`structures/`), standing on the
/// ground.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StructureFeatureDef {
    /// The structure.
    #[schemars(extend("x-ref" = "structures"))]
    pub structure: String,
    /// How many of its layers go below the ground: 0 stands it on top.
    #[serde(default)]
    pub sink: u32,
    /// Require buildable ground at all four corners, within this many blocks
    /// vertically of the centre. Omit to check only the centre.
    #[serde(default)]
    pub corner_tolerance: Option<u32>,
    /// Whether it's turned a random number of quarter turns.
    #[serde(default = "yes")]
    pub turn: bool,
}

fn yes() -> bool {
    true
}

/// `structures/<name>.json5`: a box of blocks, as layers of rows of
/// characters, each naming a block by `key`, with its block entities'
/// data. The `structure` command saves one from the world.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StructureDef {
    /// What each character means: a block state, named as in a save
    /// (`log[axis=y,wood=oak]`). A space leaves a voxel as it is.
    #[schemars(extend("x-ref" = "blocks"))]
    pub key: BTreeMap<String, String>,
    /// From the bottom up; each a list of rows, north to south, each
    /// row's characters west to east.
    pub layers: Vec<Vec<String>>,
    /// Block entities' data, by where in the box (`[x, y, z]` from its
    /// lowest corner).
    #[serde(default)]
    pub block_entities: Vec<StructureBlockEntityDef>,
}

/// A block entity's data in a structure.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StructureBlockEntityDef {
    pub at: [i32; 3],
    /// Each part's saved form, by its key, as a chunk saves it.
    pub parts: BTreeMap<String, StructurePartDef>,
}

/// A block entity part's saved form: what version of it, and its value.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StructurePartDef {
    pub version: u32,
    pub value: crate::block_entity::Value,
}

/// Fluid released into the space left by a broken natural log.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LogFluidDef {
    /// Only matching logs of this tree release fluid.
    #[schemars(extend("x-ref" = "blocks"))]
    pub logs: MatcherDef,
    /// The fluid block to release.
    pub fluid: StateDef,
    /// Blocks per log, above zero and at most one.
    pub fill: f32,
}

/// A tree: a trunk and a crown of leaves, in one of its forms.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TreeDef {
    /// The trunk, upright.
    pub log: StateDef,
    pub leaves: StateDef,
    /// How its whole stem is cut at once. Left out, it isn't: each log
    /// is mined on its own.
    #[serde(default)]
    pub felling: Option<FellingDef>,
    /// Ticks until the last unsupported leaves fall (20 per second).
    /// Zero (the default) keeps them.
    #[serde(default)]
    pub leaf_decay: u32,
    /// A finite spill from terrain logs. Placed and sapling-grown logs stay dry.
    #[serde(default)]
    pub log_fluid: Option<LogFluidDef>,
    /// The script whose `on_fell` is asked what happens as a player fells
    /// it, in the mod's `scripts/`. See "Felling trees" in
    /// `docs/scripting.md`.
    #[serde(default)]
    #[schemars(extend("x-ref" = "scripts"))]
    pub script: Option<String>,
    /// Its forms, one picked for each tree by their weights.
    pub forms: Vec<TreeFormDef>,
}

/// How a tree's whole stem is cut at once, by mining one of its logs.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FellingDef {
    /// The kind of tool that does it, as an item's `tool` names its own.
    pub tool: String,
    /// Extra hardness per additional log, as a fraction of one log: 0
    /// to 1.
    pub cost: f32,
    /// What the cut of a sneaking player does.
    #[serde(default)]
    pub sneaking: SneakingCutDef,
    /// What a tool does that hasn't the durability left to pay for every
    /// log.
    #[serde(default)]
    pub too_worn: TooWornDef,
    /// Which of the tree's logs come down.
    #[serde(default)]
    pub logs: FelledLogsDef,
    /// The fewest hits it takes, however good the tool: 1 to 100. Left
    /// out, 2.
    #[serde(default = "two")]
    pub min_hits: u32,
    /// How much each additional log wears the tool, as a share of what
    /// mining it on its own would: 0 for nothing, up to 10. Left out, 1.
    #[serde(default = "default_one")]
    pub wear: f32,
}

fn two() -> u32 {
    2
}

/// What the cut of a sneaking player does to a tree that can be felled.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SneakingCutDef {
    /// It cuts the one log, as if the tree weren't felled.
    #[default]
    Log,
    /// It fells the tree, as standing does.
    Tree,
    /// Only a sneaking player fells the tree: standing cuts one log.
    Only,
}

/// What a tool too worn to pay for every log of a tree does.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TooWornDef {
    /// It cuts the one log.
    #[default]
    Log,
    /// It cuts as many logs as it can pay for, those nearest the cut
    /// first.
    Part,
    /// It fells the whole tree, and breaks.
    Tree,
}

/// Which logs of a tree come down when it's felled.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FelledLogsDef {
    /// All of them, below the cut too.
    #[default]
    All,
    /// The one cut and those higher up, leaving a stump.
    Above,
}

/// One form of a tree: an upright trunk with a crown, `{ trunk, crown }`,
/// a shape saved in a structure, `{ structure }`, or one a script gives
/// each tree, `{ script }`.
#[derive(Debug, Clone, PartialEq)]
pub enum TreeFormDef {
    Trunk(TrunkFormDef),
    Structure(StructureFormDef),
    Script(ScriptFormDef),
}

/// A tree with an upright trunk and a crown around it.
#[derive(JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TrunkFormDef {
    /// How likely this form is, against the others'.
    #[serde(default = "one")]
    pub weight: u32,
    /// The trunk's height, from the first to the second, both included.
    pub trunk: [i32; 2],
    pub crown: CrownDef,
    /// What's on top of the trunk.
    #[serde(default)]
    pub top: TopDef,
}

/// A tree in a shape saved in a structure, branches, bends and all.
#[derive(JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StructureFormDef {
    /// How likely this form is, against the others'.
    #[serde(default = "one")]
    pub weight: u32,
    /// The structure it's in, made only of the tree's `log` and `leaves`
    /// blocks (in any of their states, so a branch can lie on its side)
    /// and air, which is left out. Its bottom layer stands on the ground.
    #[schemars(extend("x-ref" = "structures"))]
    pub structure: String,
    /// Where in the structure's bottom layer the tree grows from, `[x, z]`:
    /// a log. Left out, its middle.
    #[serde(default)]
    pub root: Option<[u32; 2]>,
    /// Whether each tree is turned one of four ways. On by default.
    #[serde(default = "yes")]
    pub turn: bool,
}

/// A tree whose every block a script says.
#[derive(JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScriptFormDef {
    /// How likely this form is, against the others'.
    #[serde(default = "one")]
    pub weight: u32,
    /// The script whose `on_shape(tree)` says where each tree's logs and
    /// leaves go. It runs as the land is made, apart from other scripts,
    /// with only arithmetic and random numbers from the world's seed.
    #[schemars(extend("x-ref" = "scripts"))]
    pub script: String,
}

/// A tree's form as written, before it's told which it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TreeFormMap {
    #[serde(default = "one")]
    weight: u32,
    trunk: Option<[i32; 2]>,
    crown: Option<CrownDef>,
    top: Option<TopDef>,
    structure: Option<String>,
    root: Option<[u32; 2]>,
    turn: Option<bool>,
    script: Option<String>,
}

impl TryFrom<TreeFormMap> for TreeFormDef {
    type Error = String;

    fn try_from(form: TreeFormMap) -> Result<Self, String> {
        // A field of a form it isn't.
        let stray = |fields: &[(&str, bool)], with: &str| {
            (fields.iter().find(|(_, written)| *written)).map_or(Ok(()), |(field, _)| {
                Err(format!("a form with `{with}` has no `{field}`"))
            })
        };
        let weight = form.weight;
        if let Some(script) = form.script {
            stray(
                &[
                    ("trunk", form.trunk.is_some()),
                    ("crown", form.crown.is_some()),
                    ("top", form.top.is_some()),
                    ("structure", form.structure.is_some()),
                    ("root", form.root.is_some()),
                    ("turn", form.turn.is_some()),
                ],
                "script",
            )?;
            return Ok(Self::Script(ScriptFormDef { weight, script }));
        }
        if let Some(structure) = form.structure {
            stray(
                &[
                    ("trunk", form.trunk.is_some()),
                    ("crown", form.crown.is_some()),
                    ("top", form.top.is_some()),
                ],
                "structure",
            )?;
            return Ok(Self::Structure(StructureFormDef {
                weight,
                structure,
                root: form.root,
                turn: form.turn.unwrap_or(true),
            }));
        }
        let (trunk, crown) = match (form.trunk, form.crown) {
            (Some(trunk), Some(crown)) => (trunk, crown),
            (None, None) => {
                return Err(
                    "a form needs a `trunk` and a `crown`, a `structure` or a `script`".into(),
                );
            }
            (None, _) => return Err("missing field `trunk`".into()),
            (_, None) => return Err("missing field `crown`".into()),
        };
        stray(
            &[("root", form.root.is_some()), ("turn", form.turn.is_some())],
            "trunk",
        )?;
        Ok(Self::Trunk(TrunkFormDef {
            weight,
            trunk,
            crown,
            top: form.top.unwrap_or_default(),
        }))
    }
}

impl Forms for TreeFormDef {
    const EXPECTING: &'static str =
        "a tree's form: `{ trunk, crown }`, `{ structure }` or `{ script }`";

    fn from_map<'de, A: MapAccess<'de>>(access: A) -> Result<Self, A::Error> {
        let form: TreeFormMap = map(access)?;
        form.try_into().map_err(de::Error::custom)
    }
}

/// A tree's crown.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CrownDef {
    /// Rounded layers of leaves, each `[y, radius]`: `y` from the top of
    /// the trunk, `radius` blocks out from it.
    Layers(Vec<[i32; 2]>),
    /// A cone of tiers, wider and narrower in turn going down.
    Tiers(TiersDef),
}

#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TiersDef {
    /// The lowest tier's height above the ground, from the first to the
    /// second, both included.
    pub lowest: [i32; 2],
    /// The widest tiers' radius.
    pub widest: i32,
    /// Trunks at least this tall have tiers one wider.
    #[serde(default)]
    pub wider_from: Option<i32>,
}

/// What's on top of a tree's trunk.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TopDef {
    /// Nothing more.
    #[default]
    None,
    /// A cross of five leaves level with the top of the trunk.
    Cross,
    /// The cross, and a leaf on it.
    Spire,
}

/// `kits/<name>.json5`: what a new player starts with, on a planet
/// that names it as its `kit`.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct KitDef {
    /// The hotbar's items, slot 1 first, at most nine, and how many of
    /// each the player has.
    pub hotbar: Vec<KitItemDef>,
}

/// Some of an item a kit gives.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct KitItemDef {
    #[schemars(extend("x-ref" = "items"))]
    pub item: String,
    /// Its property values; the rest are its defaults.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    /// How many. Default 1.
    #[serde(default = "one")]
    pub count: u32,
}

fn one() -> u32 {
    1
}

/// `players/<name>.json5`: the rules a player plays by, on a planet that
/// names it in its `player`.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlayerDef {
    pub health: PlayerHealthDef,
    /// The most a survival player carries, on the scale items' `weight`
    /// is on.
    pub max_weight: f32,
    /// How far from their eyes a player breaks, places, uses and picks
    /// things up, in blocks, over 0 to 32.
    pub reach: f32,
    pub jump: JumpDef,
    /// Peak height of short forward hops onto one-block steps, in blocks
    /// (above 1 through 1.5). Enables carrying momentum up a ledge.
    pub step_hop: Option<f32>,
    /// Seconds to remember a jump pressed before landing (0 through 0.5).
    #[serde(default)]
    pub jump_buffer: f32,
    /// Collecting dropped items by walking near them. Left out, a player
    /// picks each up only by aiming at it and using it, which works either
    /// way.
    #[serde(default)]
    pub pickup: Option<PickupDef>,
    pub hand: HandDef,
    /// How falls hurt a survival player. Left out, they don't.
    #[serde(default)]
    pub fall: Option<FallDef>,
    /// Where they can wear things, one in each, by what items' `wear.slots`
    /// and saves call it. As tags' names, not qualified with the mod, so
    /// other mods' items go in it too. One that no item goes in isn't shown.
    #[serde(default)]
    pub wears: BTreeMap<String, WearSlotDef>,
    /// What an item they put down lies there as (Shift and right click, with
    /// one that places no block): a block with `laid_item`, by id. It goes
    /// where that block can be placed. Left out, they can't.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub lays: Option<String>,
}

/// A place a player can wear something.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WearSlotDef {
    /// What players are shown. Left out, what it's called, in title case.
    #[serde(default)]
    pub name: Option<String>,
    /// Where it's shown among the others, the lowest first; those with the
    /// same are in order of what they're called. Default 0.
    #[serde(default)]
    pub order: i32,
}

/// A player's `health`.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlayerHealthDef {
    /// The most they have, and what they start and respawn with.
    pub max: f32,
    /// How it comes back on its own. Left out, it doesn't.
    #[serde(default)]
    pub regen: Option<RegenDef>,
    /// What the screen flashes as they're hurt, as `#rrggbb`. Default the
    /// health bar's red.
    #[serde(default)]
    pub flash: Option<String>,
    /// When its bar warns the player that it's low. Left out, it doesn't.
    #[serde(default)]
    pub warns: Option<StatWarnsDef>,
}

/// When a stat's bar warns the player, by pulsing: while it's `below` one
/// amount, `above` another, or either.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StatWarnsDef {
    /// It warns below this, more than 0 to the stat's `max`.
    #[serde(default)]
    pub below: Option<f32>,
    /// It warns above this, from 0 to less than the stat's `max`: for one
    /// that builds up (radiation).
    #[serde(default)]
    pub above: Option<f32>,
    /// The colour its bar pulses, as `#rrggbb`, which the whole screen
    /// flashes once too as it starts to. Left out, the bar dims and
    /// brightens, and the screen doesn't flash.
    #[serde(default)]
    pub flash: Option<String>,
}

/// How a player's health comes back, while the stats that say (`heals`)
/// let it.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RegenDef {
    /// Seconds after being hurt before it starts.
    pub delay: f32,
    /// How much comes back each second from then on, once a second.
    pub rate: f32,
}

/// How a player jumps. Its height and time together set how hard they're
/// pulled down, so how quickly they fall too: a high jump that's over
/// quickly falls quickly.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct JumpDef {
    /// How high it goes, in blocks, 0.1 to 32, where the planet's
    /// `gravity` is 1. A little over what it should clear: 2.25 gets up two
    /// blocks reliably. They climb out of a fluid onto a side as high.
    pub height: f32,
    /// Seconds to the top, 0.1 to 3: coming down again takes about as long.
    /// A low hop needs a short one, or its player drifts down from every
    /// ledge.
    pub rise: f32,
}

/// How a player collects the dropped items they walk near.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PickupDef {
    /// How near an item has to be to their body, in blocks, over 0 to 32.
    pub reach: f32,
    /// Seconds before they collect what they threw themselves, which also
    /// waits until they've been out of its `reach`. Others collect it at
    /// once.
    pub delay: f32,
}

/// Mining by hand: with nothing held, or on a block that needs no tool,
/// with anything.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HandDef {
    /// How much hardness each hit takes off a block that needs no tool.
    pub damage: f32,
    /// Seconds between hits, 0.05 to 5, and between those of a tool that
    /// doesn't say.
    pub interval: f32,
    /// What a player sees of their own hand. Left out, they see only what
    /// it holds.
    #[serde(default)]
    pub look: Option<HandLookDef>,
}

/// A player's own right hand, as they see it: boxes, in pixels of an item
/// it holds. X is to the right, Y up and Z back towards the player, from
/// the middle of the grip, where a tool's handle stands up through it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HandLookDef {
    /// The hand, which turns at the wrist (4 back from the grip) as it
    /// swings, with what it holds.
    pub hand: Vec<HandBoxDef>,
    /// The arm behind it, which should be long enough to leave the screen:
    /// 32 back is as far as a box goes.
    #[serde(default)]
    pub arm: Vec<HandBoxDef>,
    /// The hand and arm show only while they hold nothing.
    #[serde(default)]
    pub empty_only: bool,
}

/// A box of one colour.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HandBoxDef {
    /// Its lowest corner: X, Y and Z, each from -5.
    pub from: [f32; 3],
    /// Its highest: more than `from` each way, X and Y to 5, Z to 32.
    pub to: [f32; 3],
    /// Its colour, as `#rrggbb`, in full light.
    pub color: String,
}

/// How falls hurt a player who lands.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FallDef {
    /// The farthest they fall unhurt, in blocks, where the planet's
    /// `gravity` is 1: a fall's height counts times that.
    pub safe: f64,
    /// Health a fall takes for each block, or part of one, past `safe`.
    pub damage: f32,
    /// How much of their body has to be under a fluid for it to break a
    /// fall, from 0 (any) to 1 (all of it).
    pub fluid: f64,
    /// What everyone is told if it kills them, with `{player}` for their
    /// name. Default "{player} died".
    #[serde(default = "died")]
    pub death: String,
}

/// `stats/<name>.json5`: a survival stat every player has beside health
/// (hunger, say): its most, how it changes over time, what happens when
/// it runs out, and its bar on the HUD.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StatDef {
    /// Fraction of walking speed while this stat warns, above 0 through 1.
    /// The strongest slowdown applies. Swimming and flight are unaffected.
    #[serde(default)]
    pub walk_when_warned: Option<f32>,
    /// Start this stat afresh on arrival on another planet.
    #[serde(default)]
    pub reset_on_travel: bool,
    /// A breathing reserve. Avoid respawning where it would drain at rest.
    #[serde(default)]
    pub breath: bool,
    /// Hide the entire HUD row while this stat is full.
    #[serde(default)]
    pub hide_when_full: bool,
    /// What it's called, to show.
    pub name: String,
    /// The most a player has.
    pub max: f32,
    /// What a new (or respawned) player starts with, from 0 to `max`.
    /// Default `max`.
    #[serde(default)]
    pub start: Option<f32>,
    /// Its bar's colour on the HUD, as `#rrggbb`.
    pub color: String,
    /// Where its bar goes on the HUD, after health: lower first, then in
    /// load order. Default 0.
    #[serde(default)]
    pub order: i32,
    /// How much it changes each second on its own, in survival: negative
    /// drains it, positive brings it back. Default 0.
    #[serde(default)]
    pub rate: f32,
    /// How much more it changes for what the player does, in survival.
    /// Default nothing.
    #[serde(default)]
    pub activity: ActivityDef,
    /// What happens while it's at none. It needs a `start` above 0. Default
    /// nothing.
    #[serde(default)]
    pub at_none: Option<AtLimitDef>,
    /// What happens while it's at its most, for one that builds up
    /// (radiation). It needs a `start` below `max`. Default nothing.
    #[serde(default)]
    pub at_most: Option<AtLimitDef>,
    /// Health comes back on its own only while this stat is above
    /// `above` (the player is fed), using `cost` of it for each health
    /// that comes back. Default: it has no say in health.
    #[serde(default)]
    pub heals: Option<HealsDef>,
    /// When its bar warns the player. Left out, it doesn't.
    #[serde(default)]
    pub warns: Option<StatWarnsDef>,
}

/// How a stat lets health come back: only while it's above `above`,
/// using `cost` of it for each health.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HealsDef {
    pub above: f32,
    pub cost: f32,
}

/// How much a stat changes for what a player does, beside its `rate`:
/// negative drains it. Each is 0 unless given.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct ActivityDef {
    /// Each second sprinting.
    #[serde(default)]
    pub sprinting: f32,
    /// Each jump.
    #[serde(default)]
    pub jumping: f32,
    /// Each second mining a block.
    #[serde(default)]
    pub mining: f32,
}

/// What eating an item does.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FoodDef {
    /// How much each stat comes back, by stat: `health`, or a stat a mod
    /// defines (`stats/`), as a reference (`hunger` is this mod's).
    #[schemars(extend("x-ref-keys" = "stats"))]
    pub feeds: BTreeMap<String, f32>,
    /// Seconds of holding right click it takes to eat. Default 1.5.
    #[serde(default = "eating_time")]
    pub time: f32,
    /// The item eating one leaves the player with (`"bowl"`), in its
    /// default state. Default none.
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub leaves: Option<String>,
}

fn eating_time() -> f32 {
    1.5
}

/// What a stat at none, or at its most, does to the player.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AtLimitDef {
    /// Health it takes each second.
    pub damage: f32,
    /// What everyone is told if it kills the player, with `{player}` for
    /// their name. Default "{player} died".
    #[serde(default = "died")]
    pub death: String,
}

fn died() -> String {
    "{player} died".into()
}

/// `quests/<name>.json5`: something a player is guided to do, with the
/// goals that finish it, the quests it follows and what it gives.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct QuestDef {
    /// What it's called, to show.
    pub title: String,
    /// What it says to the player: why, and how.
    #[serde(default)]
    pub text: String,
    /// The quest line it's listed under, to show. Default the mod's name.
    #[serde(default)]
    pub line: Option<String>,
    /// The quests it follows, as references: it opens once they're all
    /// done. Default none: it's open from the start.
    #[serde(default)]
    #[schemars(extend("x-ref" = "quests"))]
    pub after: Vec<String>,
    /// What finishes it, at least one: each must be done, in any order.
    pub goals: Vec<GoalDef>,
    /// The items it gives when it's done. Default none.
    #[serde(default)]
    pub rewards: Vec<KitItemDef>,
}

/// `clues/<name>.json5`: something a player learns of the world's
/// story, kept in their journal once found: a log, a note, what they
/// made of a place. A script finds it for a player
/// (`player:find_clue`), or reading a block or analysing an item does.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ClueDef {
    /// What it's called in the journal.
    pub title: String,
    /// What it says in the journal.
    #[serde(default)]
    pub text: String,
    /// The place or thread it's listed under in the journal. Default the
    /// mod's name.
    #[serde(default)]
    pub thread: Option<String>,
    /// The clues it leads to or follows from, as references: the journal
    /// shows the links both ways, and those not found yet as unknown.
    /// Default none.
    #[serde(default)]
    #[schemars(extend("x-ref" = "clues"))]
    pub connects: Vec<String>,
    /// The blocks reading finds it in: using (right click) one of those
    /// this matcher matches finds it and opens the journal at it. Default
    /// none. A block read can't also have a screen (a machine's, a
    /// gravestone's); a block's script with `on_use` comes first.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub read: Option<MatcherDef>,
    /// The items analysing finds it in: using (right click) one of those
    /// this matcher matches, in hand, finds it, and keeps the item.
    /// Default none. Like an item that `teaches`, such an item can't also
    /// place a block, be eaten, or have a script or an action.
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub analyse: Option<MatcherDef>,
}

/// One thing a quest asks for: exactly one of `have`, `make`, `place`,
/// `mine`, `reach`, `clue` and `script`.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct GoalDef {
    /// Carry `count` of the items this matcher matches at once.
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub have: Option<MatcherDef>,
    /// For a `have` goal, count only the most numerous matching item variant.
    #[serde(default)]
    pub same_item: bool,
    /// Make `count` of the items this matcher matches, by hand.
    #[serde(default)]
    #[schemars(extend("x-ref" = "items"))]
    pub make: Option<MatcherDef>,
    /// Place `count` of the blocks this matcher matches.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub place: Option<MatcherDef>,
    /// Mine `count` of the blocks this matcher matches.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub mine: Option<MatcherDef>,
    /// Go somewhere.
    #[serde(default)]
    pub reach: Option<ReachDef>,
    /// Find this clue.
    #[serde(default)]
    #[schemars(extend("x-ref" = "clues"))]
    pub clue: Option<String>,
    /// A goal a script moves on (`player:progress(quest, goal, count)`)
    /// or completes (`player:complete(quest, goal)`), by this name, which
    /// is unique in its quest.
    #[serde(default)]
    pub script: Option<String>,
    /// How many, for `have`, `make`, `place`, `mine` and `script`.
    /// Default 1.
    #[serde(default = "one")]
    pub count: u32,
    /// What it says on the quest screen. Default one made from the goal
    /// (`Have Log`; how many shows beside it), but a `script` goal, or one whose matcher matches
    /// things of more than one name, needs it.
    #[serde(default)]
    pub text: Option<String>,
}

/// Where a `reach` goal asks the player to go: every part given must hold
/// of their feet, at least one.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReachDef {
    /// Within `within` blocks of this point.
    #[serde(default)]
    pub near: Option<[f64; 3]>,
    /// How near `near` they must be, with `near`. Default 4.
    #[serde(default)]
    pub within: Option<f64>,
    /// Lower than this height.
    #[serde(default)]
    pub below: Option<f64>,
    /// Higher than this height.
    #[serde(default)]
    pub above: Option<f64>,
}

/// The view from inside a fluid.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FluidViewDef {
    /// The fog's color, as `#rrggbb`.
    pub color: String,
    /// How far you can see, in blocks.
    pub distance: f32,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct VariantDef {
    /// What each property must be for the variant to apply.
    #[serde(default)]
    pub when: BTreeMap<String, Condition>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    #[schemars(extend("x-ref" = "models"))]
    pub model: Option<String>,
    /// Slot to texture. Variants merge into this rather than replace it.
    #[serde(default)]
    pub textures: BTreeMap<String, TextureRef>,
    /// Degrees about X, then Y, then Z; multiples of 90.
    #[serde(default)]
    pub rotate: Option<[i32; 3]>,
    /// The light the block gives off: red, green and blue levels, 0 to 15.
    #[serde(default)]
    pub light: Option<[u8; 3]>,
    /// Stretch the last seven levels of this light over twice the distance.
    /// Visual only. Inherits the previous value unless set.
    #[serde(default)]
    pub extended_light: Option<bool>,
    /// Which of its faces glow and how brightly, replacing the block's.
    #[serde(default)]
    pub glows: Option<BTreeMap<String, u8>>,
    /// How the variant's faces are drawn, replacing the block's.
    #[serde(default)]
    pub render: Option<Render>,
    /// Particles it gives off all the time, replacing the block's.
    #[serde(default)]
    pub gives_off: Option<GivesOffDef>,
}

/// A model a block state adds to its own, where `when` matches.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PartDef {
    /// What each property must be for the part to be added, as in a
    /// variant. Left out, it always is.
    #[serde(default)]
    pub when: BTreeMap<String, Condition>,
    /// `{property}` is replaced by its value.
    #[schemars(extend("x-ref" = "models"))]
    pub model: String,
    /// Slot to texture, over the state's own textures for this part only.
    #[serde(default)]
    pub textures: BTreeMap<String, TextureRef>,
    /// Degrees about X, then Y, then Z; multiples of 90. Only this part
    /// turns: the block's `rotate` doesn't apply to it.
    #[serde(default)]
    pub rotate: Option<[i32; 3]>,
    /// What the block on each side named must be, a matcher, for the
    /// part to be there: drawn, bumped into and aimed at. A part with any
    /// covers no sides.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub next: BTreeMap<Direction, MatcherDef>,
}

/// How a block's faces are drawn.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum Render {
    /// Every pixel drawn solid. Its covered sides stop light and hide the
    /// faces next to them (a fluid's only some: see `Content::hides`).
    #[default]
    Opaque,
    /// Pixels with alpha under one half are holes; the rest are solid.
    /// Hides no faces next to it, and lets light through.
    Cutout,
    /// Pixels blend with what's behind them by their alpha. Hides only the
    /// same block's translucent faces next to it, and lets light through.
    Translucent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    pub fn values(&self) -> &[String] {
        match self {
            OneOrMany::One(value) => std::slice::from_ref(value),
            OneOrMany::Many(values) => values,
        }
    }
}

/// `items/<name>.json5`. An item with the same name as a block replaces
/// that block's own item, keeping whatever it doesn't set.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct ItemDef {
    /// `{property}` is replaced by its value, or its material's name.
    #[serde(default)]
    pub name: Option<String>,
    /// What it's for, shown in its tooltip under the name, with
    /// `{property}` for its name or `{property.description}` for its material's tooltip. A block's item takes its
    /// block's unless it has its own.
    #[serde(default)]
    pub description: Option<String>,
    /// Each property's values and default. Not for a block's own item,
    /// which has the block's.
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyDef>,
    /// The icon.
    #[serde(default)]
    pub texture: Option<TextureRef>,
    /// The block it places: its default state, with any properties it
    /// shares with the item set to the item's values.
    #[serde(default)]
    #[schemars(extend("x-ref" = "blocks"))]
    pub block: Option<String>,
    /// Every one of it is unique: copies never merge into one count in an
    /// inventory, as they carry their own data (`data`).
    #[serde(default)]
    pub unique: Option<bool>,
    /// What each copy of a unique item starts with in its data, which
    /// scripts read and change (`item.data`): a table of plain values.
    #[serde(default)]
    pub data: Option<BTreeMap<String, crate::block_entity::Value>>,
    /// A bar on the item's slot for a number in its `data`: how charged it
    /// is, say.
    #[serde(default)]
    pub bar: Option<ItemBarDef>,
    /// How hard each state is. Left out, the block it places' (for a
    /// block's item, the state it places), or 0.
    #[serde(default)]
    pub hardness: Option<Attribute>,
    /// What one of each state weighs, on the game's weight scale (stone 2
    /// a block, a tool 1 or 2). Left out, what the
    /// block it places weighs, or 0.
    #[serde(default)]
    pub weight: Option<Attribute>,
    /// Named numbers for each state. Left out, a stat is the block it
    /// places' (for a block's item, the state it places').
    #[serde(default)]
    pub stats: BTreeMap<String, Attribute>,
    /// The category it's listed under in the inventory. Left out, a
    /// block's item is in the block's.
    #[serde(default)]
    #[schemars(extend("x-ref" = "categories"))]
    pub category: Option<String>,
    /// What using it (right click) does, besides placing its block.
    #[serde(default)]
    pub action: Option<ItemAction>,
    /// The script whose `on_use` hook runs when it's used: a script id, as
    /// for a block's. A block's item doesn't take its block's script.
    #[serde(default)]
    #[schemars(extend("x-ref" = "scripts"))]
    pub script: Option<String>,
    /// Shift and right click with it is its own, for its script to read
    /// (`player.sneaking`): it uses the item, and never puts it down, as it
    /// does others (a player's `lays`).
    #[serde(default)]
    pub uses_shift: bool,
    /// Aim at fluid surfaces to place the block on them. Otherwise the
    /// crosshair passes through fluid when placing.
    #[serde(default)]
    pub place_on_fluid: bool,
    /// It holds fluid, as a bucket does (see `fluid_container`).
    #[serde(default)]
    pub fluid_container: Option<FluidContainerDef>,
    /// The light it gives off in a player's hand: red, green and blue, 0
    /// to 15 each. Left out, that of the block it places.
    #[serde(default)]
    pub light: Option<[u8; 3]>,
    /// Stretch the last seven levels of this light over twice the distance.
    /// Visual only. With no item light, both settings come from the block.
    #[serde(default)]
    pub extended_light: Option<bool>,
    /// Its icon is turned over when it's drawn in a player's hand, along
    /// the line from its bottom left corner to its top right one. The hand
    /// holds an icon by its bottom left corner with its right side to the
    /// front, so a tool whose working edge is drawn on the left, as an
    /// axe's often is, needs this to be held edge first. Nothing to an
    /// item drawn as its block.
    #[serde(default)]
    pub flip_in_hand: bool,
    /// Its icon stands as it's drawn when it's in a player's hand, held by
    /// the bottom of it, as a torch or a bucket is, rather than by its
    /// bottom left corner, where a tool's handle is drawn. An item that
    /// places a block is held so unless this says `false`, and any other
    /// only if it says `true`. Nothing to an item drawn as its block.
    pub upright_in_hand: Option<bool>,
    /// It's eaten: holding right click with it in hand eats one, feeding
    /// the player's stats.
    #[serde(default)]
    pub food: Option<FoodDef>,
    /// It's worn: where, and what it does there.
    #[serde(default)]
    pub wear: Option<WearDef>,
    /// It's a tool: what kind, how much damage its hits do to the blocks
    /// that need that kind, its level and how it wears.
    #[serde(default)]
    pub tool: Option<ItemToolDef>,
    /// The items a tool is put together from, each by the property of the
    /// tool's that says which it has: every one of its properties is a
    /// part's. A player takes it apart, and changes its parts for others,
    /// in their inventory. It weighs what they do together, so it has no
    /// `weight`, and it's `unique`.
    #[serde(default)]
    pub parts: BTreeMap<String, ItemPartDef>,
    /// What eating it, wearing it out and overheating it sound like,
    /// where that isn't what every item sounds like.
    #[serde(default)]
    pub sounds: ItemSoundsDef,
    /// Recipes that analysing it teaches: using it (right click) learns
    /// them. Each is a recipe file's id, for every combination of its
    /// materials, or a block a shape's `recipe` makes (`slab(planks)`).
    #[serde(default)]
    #[schemars(extend("x-ref" = "recipes"))]
    pub teaches: Vec<String>,
    /// A name or icon for the states a condition matches, as a block's
    /// variants change its states.
    #[serde(default)]
    pub variants: Vec<ItemVariantDef>,
    /// Groups it's in, which recipe inputs (`{ item: "#fuel" }`) and item
    /// port filters pick items by. A block's item is in its block's tags
    /// too. Names aren't qualified with the mod, so another mod's items
    /// join in.
    #[serde(default)]
    pub tags: Vec<String>,
}

/// `wear` on an item: a player can put it on. Worn, it's out of what they
/// carry, so it weighs nothing against what they can and isn't used up by
/// crafting.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WearDef {
    /// Where it goes, any one of these: each one of a player's `wears`.
    pub slots: Vec<String>,
    /// How it changes the rules of the player wearing it, added to those of
    /// all else they wear.
    #[serde(default)]
    pub adds: WearAddsDef,
    /// The light it gives off while it's worn: red, green and blue, 0 to 15
    /// each. With others, and what's in the player's hand, the brightest of
    /// each colour shows. Left out, none.
    #[serde(default)]
    pub light: Option<[u8; 3]>,
    /// Stretch the last seven levels of this light over twice the distance.
    /// Visual only. Applies while worn, independently of the hand.
    #[serde(default)]
    pub extended_light: Option<bool>,
}

/// What something worn adds to the rules of the player wearing it.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct WearAddsDef {
    /// Fraction of direct contact damage prevented, from 0 to 1. Strongest wins.
    #[serde(default)]
    pub contact_protection: f32,
    /// Fraction of atmospheric breath loss prevented, from 0 to 1. Strongest wins.
    #[serde(default)]
    pub breath_protection: f32,
    /// How much more they carry, on the scale of their `max_weight`. A
    /// player can't take off what they couldn't carry everything without.
    #[serde(default)]
    pub max_weight: f32,
}

/// One of the parts an item is put together from.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ItemPartDef {
    /// The item it is on its own. It has one property, which takes every
    /// value the tool's does: its material.
    #[schemars(extend("x-ref" = "items"))]
    pub item: String,
    /// It's what wears out, and the tool with it: `tool.durability` goes by
    /// it alone, and its wear stays with it when it's taken off. One part
    /// is, whose item is `unique`; none of an item that never wears out.
    #[serde(default)]
    pub wears: bool,
}

/// A bar along the bottom of an item's slot, for a number in its `data`,
/// which its tooltip says too.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ItemBarDef {
    /// The name in the item's `data` of the number it shows.
    pub data: String,
    /// What the number is when the bar's full, more than 0.
    pub max: f32,
    /// The bar's colour, as `#rrggbb`.
    pub color: String,
    /// What the tooltip calls it. Default `data`'s name, `Charge` for
    /// `charge`.
    #[serde(default)]
    pub name: Option<String>,
}

/// Changes the item states whose properties match `when`: every variant
/// that matches applies, in order, so a later one wins.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ItemVariantDef {
    /// What each property must be, as in a block's variant.
    #[serde(default)]
    pub when: BTreeMap<String, Condition>,
    /// Replaces the item's name.
    #[serde(default)]
    pub name: Option<String>,
    /// Replaces the item's icon.
    #[serde(default)]
    pub texture: Option<TextureRef>,
}

/// `fluid_container` on an item: it holds some of one fluid.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FluidContainerDef {
    /// Water soil through a plant, up to this amount per plot in blocks.
    /// Caps the resulting level, so a second click doesn't flood it.
    #[serde(default)]
    pub water_to: Option<f32>,
    /// The most it holds, in blocks of fluid.
    pub capacity: f32,
}

/// A built-in thing an item does when it's used (right clicked).
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemAction {
    /// Blocks a conduit's face, or opens it again (see `wrench`).
    Wrench,
}

/// `categories/<name>.json5`: a heading items are listed under in the
/// inventory.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CategoryDef {
    pub name: String,
    /// Where it comes among the categories: lowest first, ties by id.
    #[serde(default)]
    pub order: i32,
}

/// The tool a block needs, over its material's (see [`BlockDef::tool`]).
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BlockToolDef {
    /// A kind of tool, as items name theirs (`pickaxe`, `axe`, ...), or
    /// `hand` for a block that breaks by hand, whatever it's made of. Left
    /// out, its material's.
    #[serde(default)]
    pub kind: Option<String>,
    /// The least level of tool that damages it. Left out, its materials'
    /// for the same kind, or 0.
    #[serde(default)]
    pub level: Option<f32>,
}

/// What an item is as a tool (see [`ItemDef::tool`]).
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ItemToolDef {
    /// Its kind, or a list of them, which the `tool.kind` of materials and
    /// blocks name. It damages only what needs one of them (and, no better
    /// than a hand, what needs no tool).
    pub kind: OneOrMany,
    /// How much hardness each of its hits takes off what needs it: an
    /// attribute, whose materials' stat is `tool_damage`. A block breaks
    /// once its hardness is gone.
    pub damage: Attribute,
    /// Seconds between hits (0.05 to 5), fixed or from the materials'
    /// `tool_interval` stat. Left out, the planet's bare hand interval.
    #[serde(default)]
    pub interval: Option<Attribute>,
    /// Its level, against the one a block needs: an attribute, whose
    /// materials' stat is `tool_level`. Default 0.
    #[serde(default)]
    pub level: Option<Attribute>,
    /// How much use it has in it before it breaks: an attribute, whose
    /// materials' stat is `tool_durability`. Left out, it never wears.
    /// Only a `unique` item can have one, as each copy wears on its own.
    #[serde(default)]
    pub durability: Option<Attribute>,
    /// How much of its `durability` each hit that does damage costs.
    /// Default 1.
    #[serde(default = "default_one")]
    pub wear: f32,
    /// Whether it works by being held to a block rather than swung, as a
    /// drill does: the hand shakes instead of swinging, and a hit that does
    /// less than its `damage` (the last of a block) costs that much less
    /// `wear`, so what it costs goes by the damage it does. Give it a short
    /// `interval`.
    #[serde(default)]
    pub steady: bool,
    /// Set for a tool that heats up as it works, and overheats.
    #[serde(default)]
    pub heat: Option<ToolHeatDef>,
}

/// A tool's `heat`: from 0, cold, to 1, where it overheats and does
/// nothing until it has vented, which leaves it cold.
#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ToolHeatDef {
    /// How much it heats each second it works: an attribute, whose
    /// materials' stat is `tool_heating`.
    pub heating: Attribute,
    /// How much it cools each second it doesn't: an attribute, whose
    /// materials' stat is `tool_cooling`.
    pub cooling: Attribute,
    /// The heat it works faster from, 0 to 1. Default 0.5.
    #[serde(default = "default_hot")]
    pub hot: f32,
    /// How many times as often it hits from there, 1 to 10. Default 1.
    #[serde(default = "default_one")]
    pub speed: f32,
    /// Seconds it vents for once it overheats, 0.1 to 60.
    pub vent: f32,
    /// How it looks as it heats up. Left out, there's only its bar, in
    /// white.
    #[serde(default)]
    pub look: HeatLookDef,
    /// What's said under its bar. Left out, nothing.
    #[serde(default)]
    pub words: HeatWordsDef,
}

fn default_hot() -> f32 {
    0.5
}

/// How a tool that heats up looks, to the player holding it.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HeatLookDef {
    /// The colours of its heat bar.
    #[serde(default)]
    pub colors: HeatColorsDef,
    /// The heat it warns from that it's about to overheat, 0 to 1. Below
    /// `hot`, it's from there. Left out, it never warns.
    #[serde(default)]
    pub warn: Option<f32>,
    /// What it glows as it heats up. Left out, it doesn't.
    #[serde(default)]
    pub glow: Option<GlowDef>,
    /// How hard a `steady` one shakes while it's held to a block, cold and
    /// at its hottest, next to a steady tool that doesn't heat up: 0 (not
    /// at all) to 5 each. Default `[1, 1]`.
    #[serde(default = "even_shake")]
    pub shake: [f32; 2],
    /// A particle effect (`particles/`) that comes off it as it overheats,
    /// once.
    #[serde(default)]
    #[schemars(extend("x-ref" = "particles"))]
    pub overheats: Option<String>,
    /// What comes off it after that, for as long as it vents.
    #[serde(default)]
    pub vents: Option<VentsDef>,
}

impl Default for HeatLookDef {
    fn default() -> Self {
        Self {
            colors: HeatColorsDef::default(),
            warn: None,
            glow: None,
            shake: even_shake(),
            overheats: None,
            vents: None,
        }
    }
}

fn even_shake() -> [f32; 2] {
    [1.0, 1.0]
}

/// The colours of a tool's heat bar, as `#rrggbb`.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HeatColorsDef {
    /// While it warms up. Default white.
    #[serde(default)]
    pub warming: Option<String>,
    /// From `hot` up. Default `warming`'s.
    #[serde(default)]
    pub hot: Option<String>,
    /// From `warn` up, and while it vents. Default `hot`'s.
    #[serde(default)]
    pub over: Option<String>,
}

/// What a tool glows as it heats up: not at all cold, and most at its
/// hottest.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GlowDef {
    /// As `#rrggbb`.
    pub color: String,
    /// How much of its colour that is at its hottest, 0 to 1 (all of it).
    pub strength: f32,
}

/// What comes off a tool while it vents.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VentsDef {
    /// The particle effect (`particles/`).
    #[schemars(extend("x-ref" = "particles"))]
    pub particles: String,
    /// Seconds between one burst of it and the next, 0.05 to 60.
    pub every: f32,
}

/// What's said under a tool's heat bar. Each left out says nothing.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HeatWordsDef {
    /// From `hot` up.
    #[serde(default)]
    pub hot: String,
    /// From the look's `warn` up.
    #[serde(default)]
    pub warn: String,
    /// While it vents.
    #[serde(default)]
    pub over: String,
}

/// A number a block or item works out per state, such as its hardness or
/// weight: a number, or a base times a weighted average (or sum) of one
/// stat of its material properties' materials.
#[derive(Debug, Clone)]
pub enum Attribute {
    Fixed(f32),
    Mixed(MixedAttribute),
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct MixedAttribute {
    /// Multiplies the average, or the sum. Default 1.
    #[serde(default = "default_one")]
    pub base: f32,
    /// The materials' stat it averages: `hardness`, `weight` or one of
    /// their `stats`. Left out, the stat named like the field.
    #[serde(default)]
    pub stat: Option<String>,
    /// The value for a material without the stat. Left out, a material
    /// without it is an error.
    #[serde(default)]
    pub default: Option<f32>,
    /// Material property to how much it counts, such as
    /// `{ rock: 3, ore: 1 }`. A property at `none` doesn't count.
    pub materials: BTreeMap<String, f32>,
    /// Add up how much each material counts of its stat, rather than
    /// average them: rock with ore in it weighs the rock and the ore.
    #[serde(default)]
    pub sum: bool,
}

fn default_one() -> f32 {
    1.0
}

/// A value that can be written in more than one form: a string, a list or
/// a map. Picking the form by what's written, rather than trying each
/// (`#[serde(untagged)]`), passes on the chosen form's own error, so a
/// misspelt key in a map is named.
trait Forms: Sized {
    const EXPECTING: &'static str;

    fn from_str<E: de::Error>(_: &str) -> Result<Self, E> {
        Err(E::invalid_type(
            Unexpected::Other("a string"),
            &Self::EXPECTING,
        ))
    }

    fn from_seq<'de, A: SeqAccess<'de>>(_: A) -> Result<Self, A::Error> {
        Err(de::Error::invalid_type(Unexpected::Seq, &Self::EXPECTING))
    }

    fn from_map<'de, A: MapAccess<'de>>(_: A) -> Result<Self, A::Error> {
        Err(de::Error::invalid_type(Unexpected::Map, &Self::EXPECTING))
    }

    fn from_f64<E: de::Error>(value: f64) -> Result<Self, E> {
        Err(E::invalid_type(Unexpected::Float(value), &Self::EXPECTING))
    }

    fn from_i64<E: de::Error>(value: i64) -> Result<Self, E> {
        Err(E::invalid_type(Unexpected::Signed(value), &Self::EXPECTING))
    }

    fn from_u64<E: de::Error>(value: u64) -> Result<Self, E> {
        Err(E::invalid_type(
            Unexpected::Unsigned(value),
            &Self::EXPECTING,
        ))
    }

    fn from_bool<E: de::Error>(value: bool) -> Result<Self, E> {
        Err(E::invalid_type(Unexpected::Bool(value), &Self::EXPECTING))
    }
}

struct FormsVisitor<T>(PhantomData<T>);

impl<'de, T: Forms> Visitor<'de> for FormsVisitor<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(T::EXPECTING)
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<T, E> {
        T::from_str(value)
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<T, E> {
        T::from_f64(value)
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<T, E> {
        T::from_i64(value)
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<T, E> {
        T::from_u64(value)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<T, E> {
        T::from_bool(value)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<T, A::Error> {
        T::from_seq(seq)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::from_map(map)
    }
}

macro_rules! deserialize_forms {
    ($($ty:ty),*) => {$(
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                deserializer.deserialize_any(FormsVisitor(PhantomData))
            }
        }
    )*};
}

deserialize_forms!(
    TextureRef,
    PropertyDef,
    Condition,
    OneOrMany,
    Attribute,
    PlaceDef,
    ConnectionsDef,
    MachineRecipesDef,
    MatcherDef,
    SupportsDef,
    FeatureChoiceDef,
    CountDef,
    SlotGroupDef,
    TreeFormDef,
    LayerImagesDef
);

/// The JSON Schema of a type read in several forms ([`Forms`]): any one of
/// `forms`. Their doc comments can't reach the schema through a derive, so
/// each says its own.
macro_rules! schema_forms {
    ($($ty:ty => $description:literal: |$generator:ident| [$($form:expr),* $(,)?];)*) => {$(
        impl JsonSchema for $ty {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($ty).into()
            }

            fn json_schema($generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({
                    "description": $description,
                    "anyOf": [$($form),*],
                })
            }
        }
    )*};
}

schema_forms! {
    LayerImagesDef => "A material's own images for one texture: an image, for the one layer the material colors, or an image by layer, for a texture where it colors several. A layer goes by its `role`, or by its input's name without one.":
        |_g| [
            schemars::json_schema!({ "type": "string", "x-ref": "images" }),
            schemars::json_schema!({
                "type": "object",
                "additionalProperties": { "type": "string" },
                "x-ref": "images",
            }),
        ];
    TextureRef => "A texture as blocks and items name it: its id, or its id with materials for its `$inputs`.":
        |g| [schemars::json_schema!({ "type": "string", "x-ref": "textures" }), g.subschema_for::<BoundTexture>()];
    PropertyDef => "A block or item property: a list of values, or the materials or fluids it can be. Its default is `default`, or else its first value.":
        |g| [g.subschema_for::<Vec<String>>(), g.subschema_for::<PropertySpec>()];
    Condition => "What a variant's `when` asks of one property: a value, any of several, or none of them. A value may be `#tag`, matching every material (or fluid) with that tag.":
        |g| [g.subschema_for::<OneOrMany>(), g.subschema_for::<NotCondition>()];
    OneOrMany => "A value or a list of values.":
        |g| [g.subschema_for::<String>(), g.subschema_for::<Vec<String>>()];
    Attribute => "A number a block or item works out per state: a number, or a base times a weighted average (or sum) of one stat of its material properties' materials.":
        |g| [g.subschema_for::<f32>(), g.subschema_for::<MixedAttribute>()];
    PlaceDef => "How a property is set when the block is placed: `\"face\"`, `\"look\"` or `\"nearest\"`, or `{ from, values }` to say which value each direction gives.":
        |g| [g.subschema_for::<PlaceFrom>(), g.subschema_for::<PlaceSpec>()];
    ConnectionsDef => "What a `connections` property connects by: a rule's name (blocks with the same rule join), or `true` for a conduit, which joins by its network kind and group.":
        |_g| [schemars::json_schema!({ "type": "string" }), schemars::json_schema!({ "const": true })];
    MatcherDef => "Which blocks or items: an id or `#tag`, a list of matchers (any of them), `{ not }`, or `{ block, when, materials }` (`item` for items).":
        |g| [
            g.subschema_for::<String>(),
            g.subschema_for::<Vec<MatcherDef>>(),
            g.subschema_for::<MatcherMap>(),
        ];
    SupportsDef => "What a block stands on: a matcher of blocks, or a rule `{ side, blocks, solid }`.":
        |g| [g.subschema_for::<MatcherDef>(), g.subschema_for::<SupportMap>()];
    FeatureChoiceDef => "What a placement places: a feature's id, or for `cells` and `surface` a list of features, each with the range of the trees' pick it goes in.":
        |g| [g.subschema_for::<String>(), g.subschema_for::<Vec<GrowDef>>()];
    CountDef => "How many: a number, or `[min, max]` for one picked between them.":
        |g| [g.subschema_for::<u32>(), g.subschema_for::<(u32, u32)>()];
    TreeFormDef => "One form of a tree: an upright trunk with a crown, a shape saved in a structure, or one a script gives each tree.":
        |g| [
            g.subschema_for::<TrunkFormDef>(),
            g.subschema_for::<StructureFormDef>(),
            g.subschema_for::<ScriptFormDef>(),
        ];
    SlotGroupDef => "A group of a machine's slots: how many, `{ count, size, label, storage }` to say how many of an item each holds, what the group is called and whether it's storage, or `{ max_weight, label, storage }` for one limited by weight alone.":
        |g| [g.subschema_for::<u32>(), g.subschema_for::<SlotGroupSpec>()];
    MachineRecipesDef => "A machine's `recipes`: a recipe tag, a list of them, or `{ tags, inputs, outputs, speed, energy, power, choose, ahead }`.":
        |g| [
            g.subschema_for::<String>(),
            g.subschema_for::<Vec<String>>(),
            g.subschema_for::<MachineRecipesSpec>(),
        ];
}

fn seq<'de, T: Deserialize<'de>, A: SeqAccess<'de>>(seq: A) -> Result<T, A::Error> {
    T::deserialize(SeqAccessDeserializer::new(seq))
}

fn map<'de, T: Deserialize<'de>, A: MapAccess<'de>>(map: A) -> Result<T, A::Error> {
    T::deserialize(MapAccessDeserializer::new(map))
}

impl Forms for TextureRef {
    const EXPECTING: &'static str = "a texture id, or `{ texture, materials }`";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        Ok(TextureRef::Id(value.into()))
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        map(m).map(TextureRef::Bound)
    }
}

impl Forms for LayerImagesDef {
    const EXPECTING: &'static str = "an image, or an image for each layer by its role";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        Ok(LayerImagesDef::One(value.into()))
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        map(m).map(LayerImagesDef::Layers)
    }
}

impl Forms for PropertyDef {
    const EXPECTING: &'static str = "a list of values, or `{ values }` or `{ materials }`";

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        seq(s).map(PropertyDef::Values)
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        map(m).map(PropertyDef::Full)
    }
}

impl Forms for Condition {
    const EXPECTING: &'static str = "a value, a list of values, or `{ not }`";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        OneOrMany::from_str(value).map(Condition::Is)
    }

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        OneOrMany::from_seq(s).map(Condition::Is)
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        map(m).map(Condition::Not)
    }
}

impl Forms for MatcherDef {
    const EXPECTING: &'static str =
        "an id or `#tag`, a list of matchers, `{ not }` or `{ block/item, when, materials }`";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        Ok(MatcherDef::Id(value.into()))
    }

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        seq(s).map(MatcherDef::Any)
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        let map: MatcherMap = map(m)?;
        MatcherDef::try_from(map).map_err(de::Error::custom)
    }
}

impl Forms for CountDef {
    const EXPECTING: &'static str = "a whole number, or `[min, max]`";

    fn from_u64<E: de::Error>(value: u64) -> Result<Self, E> {
        u32::try_from(value)
            .map(CountDef::Fixed)
            .map_err(|_| E::custom("too many"))
    }

    fn from_i64<E: de::Error>(value: i64) -> Result<Self, E> {
        u32::try_from(value)
            .map(CountDef::Fixed)
            .map_err(|_| E::custom(format!("a count is a whole number, not {value}")))
    }

    fn from_f64<E: de::Error>(value: f64) -> Result<Self, E> {
        if value.fract() == 0.0 && (0.0..=u32::MAX as f64).contains(&value) {
            Ok(CountDef::Fixed(value as u32))
        } else {
            Err(E::custom(format!("a count is a whole number, not {value}")))
        }
    }

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        let [min, max]: [u32; 2] = seq(s)?;
        Ok(CountDef::Range(min, max))
    }
}

impl Forms for SlotGroupDef {
    const EXPECTING: &'static str =
        "how many slots, `{ count, size, label, storage }` or `{ max_weight, label, storage }`";

    fn from_u64<E: de::Error>(value: u64) -> Result<Self, E> {
        Self::from_f64(value as f64)
    }

    fn from_i64<E: de::Error>(value: i64) -> Result<Self, E> {
        Self::from_f64(value as f64)
    }

    fn from_f64<E: de::Error>(value: f64) -> Result<Self, E> {
        if value.fract() == 0.0 && (0.0..=u32::MAX as f64).contains(&value) {
            Ok(SlotGroupDef {
                count: Some(value as u32),
                size: None,
                max_weight: None,
                label: None,
                storage: false,
            })
        } else {
            Err(E::custom(format!(
                "how many slots is a whole number, not {value}"
            )))
        }
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        let SlotGroupSpec {
            count,
            size,
            max_weight,
            label,
            storage,
        } = map(m)?;
        Ok(SlotGroupDef {
            count,
            size,
            max_weight,
            label,
            storage,
        })
    }
}

impl Forms for FeatureChoiceDef {
    const EXPECTING: &'static str = "a feature's id, or a list of `{ feature, from, to }`";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        Ok(FeatureChoiceDef::One(value.into()))
    }

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        seq(s).map(FeatureChoiceDef::Choices)
    }
}

impl Forms for OneOrMany {
    const EXPECTING: &'static str = "a value or a list of values";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        Ok(OneOrMany::One(value.into()))
    }

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        seq(s).map(OneOrMany::Many)
    }
}

impl Forms for Attribute {
    const EXPECTING: &'static str = "a number, or `{ base, stat, materials, default, sum }`";

    fn from_f64<E: de::Error>(value: f64) -> Result<Self, E> {
        Ok(Attribute::Fixed(value as f32))
    }

    fn from_i64<E: de::Error>(value: i64) -> Result<Self, E> {
        Ok(Attribute::Fixed(value as f32))
    }

    fn from_u64<E: de::Error>(value: u64) -> Result<Self, E> {
        Ok(Attribute::Fixed(value as f32))
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        map(m).map(Attribute::Mixed)
    }
}

impl Forms for PlaceDef {
    const EXPECTING: &'static str = "`\"face\"`, `\"look\"`, or `{ from, values }`";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        let from = PlaceFrom::deserialize(de::value::StrDeserializer::<E>::new(value))?;
        Ok(PlaceDef { from, values: None })
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        let spec: PlaceSpec = map(m)?;
        Ok(PlaceDef {
            from: spec.from,
            values: spec.values,
        })
    }
}

impl Forms for ConnectionsDef {
    const EXPECTING: &'static str = "a rule's name, or `true` for a conduit";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        Ok(ConnectionsDef::Rule(value.into()))
    }

    fn from_bool<E: de::Error>(value: bool) -> Result<Self, E> {
        if value {
            Ok(ConnectionsDef::Conduit)
        } else {
            Err(E::invalid_value(Unexpected::Bool(value), &Self::EXPECTING))
        }
    }
}

impl MachineRecipesDef {
    /// Recipes named by their tags alone.
    fn of(tags: Vec<String>) -> Self {
        MachineRecipesDef {
            tags,
            inputs: None,
            outputs: None,
            speed: None,
            energy: None,
            power: None,
            choose: false,
            ahead: None,
        }
    }
}

impl Forms for MachineRecipesDef {
    const EXPECTING: &'static str = "a recipe tag, a list of them, or `{ tags, inputs, outputs, speed, energy, power, choose, ahead }`";

    fn from_str<E: de::Error>(value: &str) -> Result<Self, E> {
        Ok(Self::of(vec![value.into()]))
    }

    fn from_seq<'de, A: SeqAccess<'de>>(s: A) -> Result<Self, A::Error> {
        seq(s).map(Self::of)
    }

    fn from_map<'de, A: MapAccess<'de>>(m: A) -> Result<Self, A::Error> {
        let spec: MachineRecipesSpec = map(m)?;
        Ok(MachineRecipesDef {
            tags: spec.tags.values().to_vec(),
            inputs: spec.inputs,
            outputs: spec.outputs,
            speed: spec.speed,
            energy: spec.energy,
            power: spec.power,
            choose: spec.choose,
            ahead: spec.ahead,
        })
    }
}
