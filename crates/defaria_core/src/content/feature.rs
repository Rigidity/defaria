//! Terrain features as content: `features/<name>.json5`, things the
//! terrain generator puts in a planet's world, which its planet file names
//! (see "Features" in `docs/modding.md`): trees, which the server's
//! `worldgen::trees` grows, structures, which `worldgen::structures`
//! places, veins, which `worldgen::veins` puts in the ground, and pools,
//! which `worldgen::pools` sinks into it.

use bevy::math::IVec3;

use super::{
    BlockState, Content, FULL_FLUID, block_state, matcher,
    schema::{
        BlockFeatureDef, CrownDef, FeatureDef, FelledLogsDef, FellingDef, PoolDef, RockDef,
        RockFormDef, SneakingCutDef, StateDef, StructureFormDef, TooWornDef, TopDef, TreeDef,
        TreeFormDef, TrunkFormDef, VeinDef,
    },
};
use crate::script::ShapeScript;

/// The most blocks a tree's leaves may reach sideways from its trunk.
/// Each chunk looks for trees as far around it as the planet's widest
/// tree reaches (`Trees::reach`).
pub const MAX_TREE_REACH: i32 = 8;
/// The tallest a tree's trunk may be.
pub const MAX_TRUNK: i32 = 64;
/// The most a tree's `min_hits` may be.
pub const MAX_FELLING_HITS: u32 = 100;
/// The most a tree's felling may wear a tool for each log, against mining
/// it.
pub const MAX_FELLING_WEAR: f32 = 10.0;
/// The most blocks a vein may have.
pub const MAX_VEIN_SIZE: i32 = 64;
/// The furthest a vein's blocks may be from where it starts, each way:
/// a vein grows within the box this far around its start.
pub const VEIN_REACH: i32 = 3;
/// The furthest a pool's lobes may reach sideways from its middle, and
/// how deep one may be.
pub const MAX_POOL_SIZE: i32 = 8;
/// The furthest a pool's voxels may be from its middle, each way
/// sideways: a lobe's middle is within [`MAX_POOL_SIZE`] of it, and its
/// edge within that again. Each chunk looks for pools this far around it.
pub const POOL_REACH: i32 = 2 * MAX_POOL_SIZE;
/// The most lobes a pool may have.
pub const MAX_POOL_LOBES: i32 = 6;
/// The most air a pocket may keep over its fluid.
pub const MAX_POOL_GAP: i32 = 8;
/// The widest a rock formation may be (a lump's reach sideways).
pub const MAX_ROCK_SIZE: i32 = 8;
/// The most a rock formation's `height` may be (a thick arch, kept
/// open, may stand a little taller).
pub const MAX_ROCK_HEIGHT: i32 = 24;
/// The furthest a rock formation's voxels may be from where it stands,
/// sideways: an outcrop's widest, roughest lumps reach about 28 along its
/// line. Each chunk looks for formations this far around it.
pub const ROCK_REACH: i32 = 32;

/// A feature, baked.
#[derive(Debug, Clone, PartialEq)]
pub enum Feature {
    Tree(Tree),
    /// One block, placed on the ground, in any of these states (at least
    /// one), picked at random.
    Block(Vec<BlockState>),
    Structure(StructureFeature),
    Vein(Vein),
    Pool(Pool),
    Rock(Rock),
}

/// A rock feature: a formation of one block standing on the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct Rock {
    pub id: String,
    pub block: BlockState,
    pub form: RockFormDef,
    /// How wide: 1 to [`MAX_ROCK_SIZE`].
    pub size: (i32, i32),
    /// How tall: 1 to [`MAX_ROCK_HEIGHT`].
    pub height: (i32, i32),
    /// How much noise roughens it: 0 to 1.
    pub rough: f32,
}

/// A pool feature: a body of fluid in the ground, its open sides closed
/// with `rim`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pool {
    pub id: String,
    /// The fluid, a fluid block's state.
    pub fluid: BlockState,
    /// How far each lobe reaches sideways: 1 to [`MAX_POOL_SIZE`].
    pub size: (i32, i32),
    /// How deep each lobe is: 1 to [`MAX_POOL_SIZE`].
    pub depth: (i32, i32),
    /// How many lobes: 1 to [`MAX_POOL_LOBES`].
    pub lobes: (i32, i32),
    /// The air a pocket keeps over its fluid: 0 to [`MAX_POOL_GAP`].
    pub gap: (i32, i32),
    /// How much fluid each voxel at its surface starts with, in
    /// [`FULL_FLUID`] units: 1 to all of it.
    pub fill: u16,
    /// What closes it where the ground beside it isn't solid.
    pub rim: BlockState,
}

/// How full the voxels at a generated body of fluid's surface are, a
/// `fill` in blocks, in [`FULL_FLUID`] units: full if it's left out.
pub(super) fn bake_fill(fill: Option<f32>) -> Result<u16, String> {
    let blocks = fill.unwrap_or(1.0);
    let units = (blocks * FULL_FLUID as f32).round();
    if !(1.0..=FULL_FLUID as f32).contains(&units) {
        return Err(format!("`fill` of {blocks}: it's more than 0, up to 1"));
    }
    Ok(units as u16)
}

/// A vein feature: a cluster of one block, in place of what it replaces.
#[derive(Debug, Clone, PartialEq)]
pub struct Vein {
    pub id: String,
    pub block: BlockState,
    /// How many blocks each has: from the first to the second, 1 to
    /// [`MAX_VEIN_SIZE`].
    pub size: (i32, i32),
    /// What it replaces, sorted.
    pub replaces: Vec<BlockState>,
}

impl Vein {
    /// Whether it goes where `state` is.
    pub fn replaces(&self, state: BlockState) -> bool {
        self.replaces.binary_search(&state).is_ok()
    }
}

/// A structure feature: which structure, how far into the ground and
/// whether it's turned.
#[derive(Debug, Clone, PartialEq)]
pub struct StructureFeature {
    pub id: String,
    pub structure: std::sync::Arc<super::Structure>,
    pub sink: i32,
    pub corner_tolerance: Option<u32>,
    pub turn: bool,
}

/// The matching natural logs and their finite yield in fluid units.
#[derive(Debug, Clone, PartialEq)]
pub struct LogFluid {
    pub logs: Vec<BlockState>,
    pub fluid: BlockState,
    pub amount: u16,
}

/// A tree feature: what it's made of and the forms it grows in.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    pub id: String,
    pub log: BlockState,
    pub leaves: BlockState,
    /// Every state its logs may be in: `log`, and where a form says each
    /// block's own (a structure's), any of that block's.
    pub logs: Vec<BlockState>,
    /// Every state its leaves may be in, likewise.
    pub leaf_states: Vec<BlockState>,
    /// How its whole stem is cut at once, if it can be.
    pub felling: Option<Felling>,
    /// Ticks until its last unsupported leaves fall; zero keeps them.
    pub leaf_decay: u32,
    pub log_fluid: Option<LogFluid>,
    /// The script whose `on_fell` is called as it's felled.
    pub script: Option<String>,
    /// At least one.
    pub forms: Vec<TreeForm>,
}

/// How a tree's whole stem is cut at once (see [`FellingDef`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Felling {
    /// The kind of tool that does it.
    pub tool: String,
    /// The extra hardness of each log beyond the first, as a fraction of
    /// one's.
    pub cost: f32,
    pub sneaking: SneakingCutDef,
    pub too_worn: TooWornDef,
    pub logs: FelledLogsDef,
    /// 1 to [`MAX_FELLING_HITS`].
    pub min_hits: u16,
    /// The share of its ordinary wear each log beyond the first costs.
    pub wear: f32,
}

impl Tree {
    /// The most blocks its leaves reach sideways from the trunk.
    pub fn reach(&self) -> i32 {
        self.forms.iter().map(TreeForm::reach).max().unwrap_or(0)
    }
}

/// One form of a tree.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeForm {
    /// How likely it is, against the tree's other forms. At least 1.
    pub weight: u64,
    pub shape: TreeShape,
}

/// The shape of a tree's form.
#[derive(Debug, Clone, PartialEq)]
pub enum TreeShape {
    Trunk(Trunk),
    Structure(ShapedTree),
    /// Whatever its script says of each.
    Script(std::sync::Arc<ShapeScript>),
}

/// A trunk straight up, with a crown.
#[derive(Debug, Clone, PartialEq)]
pub struct Trunk {
    /// The trunk's height: from the first to the second, both included.
    pub trunk: (i32, i32),
    pub crown: Crown,
    pub top: Top,
}

/// A block of a shaped tree: where it is from the root, its state, and
/// whether it's a log.
pub type ShapedPart = (IVec3, BlockState, bool);

/// A tree whose every block is said.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedTree {
    /// Its blocks turned 0 to 3 quarter turns clockwise about the root:
    /// only the first, if it isn't turned.
    pub turned: Vec<Vec<ShapedPart>>,
    pub limbs: Limbs,
}

/// Where a shaped tree's logs are, and how its leaves hang on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limbs {
    /// Its highest log's height over the root, and one more.
    pub height: i32,
    /// How far sideways its logs are from the root, at most.
    pub reach: u8,
    /// How far its leaves may be from a log of their own tree and stay up:
    /// a step more than the furthest from its nearest, so a gap in a
    /// branch doesn't strip it. At least 1.
    pub hold: u8,
}

impl Limbs {
    /// Those of the tree of `parts`.
    pub fn of(parts: &[ShapedPart]) -> Self {
        let logs = || parts.iter().filter(|part| part.2).map(|part| part.0);
        let furthest = (parts.iter().filter(|part| !part.2))
            .filter_map(|leaf| logs().map(|log| apart(leaf.0, log)).min())
            .max();
        let sideways = |log: IVec3| log.x.abs().max(log.z.abs());
        Self {
            height: logs().map(|log| log.y).max().unwrap_or(0) + 1,
            reach: logs().map(sideways).max().unwrap_or(0) as u8,
            hold: (furthest.unwrap_or(0) + 1).min(u8::MAX.into()) as u8,
        }
    }
}

/// How many blocks apart two are, on the axis they're furthest apart on.
pub fn apart(a: IVec3, b: IVec3) -> i32 {
    (a - b).abs().max_element()
}

impl ShapedTree {
    fn reach(&self) -> i32 {
        (self.turned[0].iter())
            .map(|(pos, ..)| pos.x.abs().max(pos.z.abs()))
            .max()
            .unwrap_or(0)
    }
}

impl TreeForm {
    /// The most blocks it reaches sideways from its root.
    pub fn reach(&self) -> i32 {
        match &self.shape {
            TreeShape::Trunk(trunk) => trunk.reach(),
            TreeShape::Structure(shaped) => shaped.reach(),
            // There's no telling before it runs.
            TreeShape::Script(_) => MAX_TREE_REACH,
        }
    }
}

impl Trunk {
    /// The most blocks its leaves reach sideways from the trunk.
    fn reach(&self) -> i32 {
        let crown = match &self.crown {
            Crown::Layers(layers) => layers.iter().map(|&(_, radius)| radius).max().unwrap_or(0),
            Crown::Tiers {
                widest, wider_from, ..
            } => widest + wider_from.is_some() as i32,
        };
        let top = if self.top == Top::None { 0 } else { 1 };
        crown.max(top)
    }
}

/// A tree's crown.
#[derive(Debug, Clone, PartialEq)]
pub enum Crown {
    /// Rounded layers of leaves, each `(y, radius)`: `y` from the top of
    /// the trunk, `radius` blocks out from it.
    Layers(Vec<(i32, i32)>),
    /// A cone of tiers from `lowest` (a height above the ground, from the
    /// first to the second) up to the top of the trunk, wider and
    /// narrower in turn going down, at most `widest` out, or one more on
    /// trunks at least `wider_from` tall.
    Tiers {
        lowest: (i32, i32),
        widest: i32,
        wider_from: Option<i32>,
    },
}

/// What's on top of a tree's trunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    None,
    /// A cross of five leaves level with the top of the trunk.
    Cross,
    /// The cross, and a leaf on it.
    Spire,
}

/// The states a `block` feature is placed in: the one it names, with each
/// value of its `random` properties.
fn bake_block(
    def: &BlockFeatureDef,
    namespace: &str,
    content: &Content,
) -> Result<Vec<BlockState>, String> {
    // Checked as it's named first.
    block_state(&def.block, &def.properties, namespace, content)?;
    let block = content
        .block(&super::qualify(&def.block, namespace)?)
        .expect("it has a state");
    let mut choices = vec![def.properties.clone()];
    for name in &def.random {
        let property = (block.properties.iter())
            .find(|property| &property.name == name)
            .ok_or_else(|| format!("`random`: block `{}` has no property `{name}`", block.id))?;
        if choices[0].contains_key(name) {
            return Err(format!(
                "`random`: `{name}` is there twice, or in `properties` too"
            ));
        }
        choices = (choices.iter())
            .flat_map(|chosen| {
                property.values.iter().map(|value| {
                    let mut chosen = chosen.clone();
                    chosen.insert(name.clone(), value.clone());
                    chosen
                })
            })
            .collect();
    }
    (choices.iter())
        .map(|properties| block_state(&def.block, properties, namespace, content))
        .collect()
}

/// Bakes feature `id`, from mod `namespace`.
pub fn bake_feature(
    id: &str,
    def: &FeatureDef,
    namespace: &str,
    content: &Content,
) -> Result<Feature, String> {
    match def {
        FeatureDef::Tree(tree) => bake_tree(id, tree, namespace, content).map(Feature::Tree),
        FeatureDef::Block(def) => bake_block(def, namespace, content).map(Feature::Block),
        FeatureDef::Structure(def) => {
            let structure_id = super::qualify(&def.structure, namespace)?;
            let structure = content
                .structure(&structure_id)
                .ok_or_else(|| format!("`structure`: no structure `{structure_id}`"))?;
            let sink = i32::try_from(def.sink).unwrap_or(i32::MAX);
            if sink >= structure.size.y {
                return Err(format!(
                    "`sink` of {sink}: the structure is only {} tall",
                    structure.size.y
                ));
            }
            Ok(Feature::Structure(StructureFeature {
                id: id.into(),
                structure: std::sync::Arc::new(structure.clone()),
                sink,
                corner_tolerance: def.corner_tolerance,
                turn: def.turn,
            }))
        }
        FeatureDef::Vein(def) => bake_vein(id, def, namespace, content).map(Feature::Vein),
        FeatureDef::Pool(def) => bake_pool(id, def, namespace, content).map(Feature::Pool),
        FeatureDef::Rock(def) => bake_rock(id, def, namespace, content).map(Feature::Rock),
    }
}

fn bake_rock(id: &str, def: &RockDef, namespace: &str, content: &Content) -> Result<Rock, String> {
    let block = block_state(&def.block.block, &def.block.properties, namespace, content)
        .map_err(|error| format!("`block`: {error}"))?;
    if block.is_air() || content.state(block).fluid.is_some() {
        return Err(format!(
            "`block`: `{}` isn't solid: a rock formation is made of a block, not air or a fluid",
            content.block_of(block).id
        ));
    }
    let numbers = |n: [u32; 2]| n.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
    let size = range(numbers(def.size), 1, MAX_ROCK_SIZE).map_err(|e| format!("`size` {e}"))?;
    let height =
        range(numbers(def.height), 1, MAX_ROCK_HEIGHT).map_err(|e| format!("`height` {e}"))?;
    let rough = def.rough.unwrap_or(0.3);
    if !(0.0..=1.0).contains(&rough) {
        return Err(format!("`rough` of {rough}: it's 0 to 1"));
    }
    Ok(Rock {
        id: id.into(),
        block,
        form: def.form,
        size,
        height,
        rough,
    })
}

fn bake_pool(id: &str, def: &PoolDef, namespace: &str, content: &Content) -> Result<Pool, String> {
    let state = |field: &str, def: &StateDef| {
        block_state(&def.block, &def.properties, namespace, content)
            .map_err(|error| format!("`{field}`: {error}"))
    };
    let fluid = state("fluid", &def.fluid)?;
    if content.state(fluid).fluid.is_none() {
        return Err(format!(
            "`fluid`: block `{}` isn't a fluid",
            content.block_of(fluid).id
        ));
    }
    let rim = state("rim", &def.rim)?;
    if rim.is_air() || content.state(rim).fluid.is_some() {
        return Err(format!(
            "`rim`: `{}` doesn't close a pool: it's air or a fluid",
            content.block_of(rim).id
        ));
    }
    let numbers = |n: [u32; 2]| n.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
    let size = range(numbers(def.size), 1, MAX_POOL_SIZE).map_err(|e| format!("`size` {e}"))?;
    let depth = range(numbers(def.depth), 1, MAX_POOL_SIZE).map_err(|e| format!("`depth` {e}"))?;
    let lobes = range(numbers(def.lobes.unwrap_or([1, 3])), 1, MAX_POOL_LOBES)
        .map_err(|e| format!("`lobes` {e}"))?;
    let gap = range(numbers(def.gap.unwrap_or([0, 0])), 0, MAX_POOL_GAP)
        .map_err(|e| format!("`gap` {e}"))?;
    Ok(Pool {
        id: id.into(),
        fluid,
        size,
        depth,
        lobes,
        gap,
        fill: bake_fill(def.fill)?,
        rim,
    })
}

fn bake_vein(id: &str, def: &VeinDef, namespace: &str, content: &Content) -> Result<Vein, String> {
    let block = block_state(&def.block.block, &def.block.properties, namespace, content)
        .map_err(|error| format!("`block`: {error}"))?;
    let [low, high] = def.size.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
    let size = range([low, high], 1, MAX_VEIN_SIZE).map_err(|e| format!("`size` {e}"))?;
    let replaces = matcher::block_states(&def.replaces, namespace, content)
        .map_err(|error| format!("`replaces`: {error}"))?;
    // The generator keeps the sea in voxels' fluid, over air.
    if let Some(&state) =
        (replaces.iter()).find(|&&state| state.is_air() || content.state(state).fluid.is_some())
    {
        return Err(format!(
            "`replaces` matches `{}`: a vein goes only into blocks, not air or fluids",
            content.block_of(state).id
        ));
    }
    Ok(Vein {
        id: id.into(),
        block,
        size,
        replaces,
    })
}

fn bake_tree(id: &str, def: &TreeDef, namespace: &str, content: &Content) -> Result<Tree, String> {
    let state = |field: &str, def: &StateDef| {
        block_state(&def.block, &def.properties, namespace, content)
            .map_err(|error| format!("`{field}`: {error}"))
    };
    if def.forms.is_empty() {
        return Err("`forms` is empty: a tree needs a form".into());
    }
    let (log, leaves) = (state("log", &def.log)?, state("leaves", &def.leaves)?);
    let forms: Vec<TreeForm> = (def.forms.iter().enumerate())
        .map(|(i, form)| {
            let at = |error: String| format!("`forms` {}: {error}", i + 1);
            let (weight, shape) = match form {
                TreeFormDef::Trunk(form) => (form.weight, bake_trunk(form).map(TreeShape::Trunk)),
                TreeFormDef::Structure(form) => (
                    form.weight,
                    bake_shaped(form, namespace, content, log, leaves).map(TreeShape::Structure),
                ),
                TreeFormDef::Script(form) => {
                    let script = super::qualify(&form.script, namespace)
                        .and_then(|script| ShapeScript::new(id, &script, log, leaves, content))
                        .map(|script| TreeShape::Script(std::sync::Arc::new(script)));
                    (
                        form.weight,
                        script.map_err(|error| format!("`script`: {error}")),
                    )
                }
            };
            if weight == 0 {
                return Err(at("a `weight` of 0".into()));
            }
            Ok(TreeForm {
                weight: weight.into(),
                shape: shape.map_err(at)?,
            })
        })
        .collect::<Result<_, String>>()?;
    let felling = def.felling.as_ref().map(bake_felling).transpose()?;
    let script = (def.script.as_ref())
        .map(|script| super::qualify(script, namespace))
        .transpose()
        .map_err(|error| format!("`script`: {error}"))?;
    // Shaped forms' blocks are told apart by which block they are.
    let shaped = (forms.iter()).any(|form| !matches!(form.shape, TreeShape::Trunk(_)));
    let (log_block, leaf_block) = (content.state(log).block, content.state(leaves).block);
    if shaped && log_block == leaf_block {
        return Err("`log` and `leaves` are the same block, which only a `trunk` can be".into());
    }
    let states = |state: BlockState, block: usize| match shaped {
        true => content.blocks[block].states().collect(),
        false => vec![state],
    };
    let log_fluid = if let Some(spill) = &def.log_fluid {
        let fluid = block_state(
            &spill.fluid.block,
            &spill.fluid.properties,
            namespace,
            content,
        )
        .map_err(|e| format!("log_fluid.fluid: {e}"))?;
        if !content.state(fluid).is_fluid() {
            return Err("log_fluid.fluid must name a fluid".into());
        }
        let logs = matcher::block_states(&spill.logs, namespace, content)
            .map_err(|e| format!("log_fluid.logs: {e}"))?;
        if !logs.iter().any(|&s| content.state(s).block == log_block) {
            return Err("log_fluid.logs matches no logs of this tree".into());
        }
        Some(LogFluid {
            logs,
            fluid,
            amount: bake_fill(Some(spill.fill)).map_err(|e| format!("log_fluid: {e}"))?,
        })
    } else {
        None
    };
    Ok(Tree {
        log_fluid,
        logs: states(log, log_block),
        leaf_states: states(leaves, leaf_block),
        felling,
        leaf_decay: def.leaf_decay,
        script,
        id: id.into(),
        log,
        leaves,
        forms,
    })
}

fn bake_trunk(form: &TrunkFormDef) -> Result<Trunk, String> {
    let trunk = range(form.trunk, 1, MAX_TRUNK).map_err(|e| format!("`trunk` {e}"))?;
    let crown = match &form.crown {
        CrownDef::Layers(layers) => {
            for &[y, radius] in layers {
                if !(0..=MAX_TREE_REACH).contains(&radius) {
                    return Err(format!(
                        "a layer's radius of {radius}: it's 0 to {MAX_TREE_REACH}"
                    ));
                }
                if !(-MAX_TRUNK..=MAX_TRUNK).contains(&y) {
                    return Err(format!(
                        "a layer's `y` of {y}: it's -{MAX_TRUNK} to {MAX_TRUNK}"
                    ));
                }
            }
            Crown::Layers(layers.iter().map(|&[y, radius]| (y, radius)).collect())
        }
        CrownDef::Tiers(tiers) => {
            let lowest = range(tiers.lowest, 0, MAX_TRUNK).map_err(|e| format!("`lowest` {e}"))?;
            let most = MAX_TREE_REACH - tiers.wider_from.is_some() as i32;
            if !(1..=most).contains(&tiers.widest) {
                return Err(format!("`widest` of {}: it's 1 to {most}", tiers.widest));
            }
            Crown::Tiers {
                lowest,
                widest: tiers.widest,
                wider_from: tiers.wider_from,
            }
        }
    };
    let top = match form.top {
        TopDef::None => Top::None,
        TopDef::Cross => Top::Cross,
        TopDef::Spire => Top::Spire,
    };
    Ok(Trunk { trunk, crown, top })
}

/// A tree's shape from a structure made of its `log` and `leaves` blocks.
fn bake_shaped(
    form: &StructureFormDef,
    namespace: &str,
    content: &Content,
    log: BlockState,
    leaves: BlockState,
) -> Result<ShapedTree, String> {
    let id = super::qualify(&form.structure, namespace)
        .map_err(|error| format!("`structure`: {error}"))?;
    let structure = (content.structure(&id))
        .ok_or_else(|| format!("`structure`: there's no structure `{id}`"))?;
    if !structure.block_entities.is_empty() {
        return Err(format!(
            "`{id}` has block entities, which a tree's blocks can't"
        ));
    }
    let size = structure.size;
    let root = match form.root {
        None => IVec3::new(size.x / 2, 0, size.z / 2),
        Some([x, z]) if x < size.x as u32 && z < size.z as u32 => IVec3::new(x as i32, 0, z as i32),
        Some([x, z]) => {
            return Err(format!(
                "a `root` of [{x}, {z}]: `{id}` is {} by {} blocks, counted from 0",
                size.x, size.z
            ));
        }
    };
    let block = |state: BlockState| content.state(state).block;
    let mut parts: Vec<ShapedPart> = Vec::new();
    for &(pos, state) in &structure.blocks {
        if state.is_air() {
            continue;
        }
        let is_log = block(state) == block(log);
        if !is_log && block(state) != block(leaves) {
            return Err(format!(
                "`{id}` has `{}` at {pos}: a tree is only its `log` and `leaves` blocks",
                content.block_of(state).id
            ));
        }
        let offset = pos - root;
        if offset.x.abs().max(offset.z.abs()) > MAX_TREE_REACH {
            return Err(format!(
                "`{id}` reaches further than {MAX_TREE_REACH} blocks from its `root`"
            ));
        }
        parts.push((offset, state, is_log));
    }
    if !parts.iter().any(|part| part.0 == IVec3::ZERO && part.2) {
        return Err(format!(
            "`{id}` has no log at its `root`, [{}, {}] of its bottom layer",
            root.x, root.z
        ));
    }
    let turns = if form.turn { 4 } else { 1 };
    let turned = (0..turns).map(|turns: u8| {
        (parts.iter())
            .map(|&(pos, state, log)| {
                let pos = (0..turns).fold(pos, |p, _| IVec3::new(-p.z, p.y, p.x));
                (pos, content.turned(state, turns), log)
            })
            .collect()
    });
    Ok(ShapedTree {
        limbs: Limbs::of(&parts),
        turned: turned.collect(),
    })
}

fn bake_felling(def: &FellingDef) -> Result<Felling, String> {
    super::bake::check_tool_kind("felling.tool", &def.tool)?;
    if !(0.0..=1.0).contains(&def.cost) {
        return Err("`felling.cost` must be between 0 and 1".into());
    }
    if !(1..=MAX_FELLING_HITS).contains(&def.min_hits) {
        return Err(format!(
            "`felling.min_hits` must be between 1 and {MAX_FELLING_HITS}"
        ));
    }
    if !(0.0..=MAX_FELLING_WEAR).contains(&def.wear) {
        return Err(format!(
            "`felling.wear` must be between 0 and {MAX_FELLING_WEAR}"
        ));
    }
    Ok(Felling {
        tool: def.tool.clone(),
        cost: def.cost,
        sneaking: def.sneaking,
        too_worn: def.too_worn,
        logs: def.logs,
        min_hits: def.min_hits as u16,
        wear: def.wear,
    })
}

/// `[low, high]` as a range, if it is one within `min` to `max`.
fn range([low, high]: [i32; 2], min: i32, max: i32) -> Result<(i32, i32), String> {
    if low > high {
        return Err(format!("of {low} to {high}: the first is the lowest"));
    }
    if low < min || high > max {
        return Err(format!("of {low} to {high}: it's within {min} to {max}"));
    }
    Ok((low, high))
}

#[cfg(test)]
mod tests {
    use crate::{
        content::{block_with, fixture},
        testing::test_mods,
    };

    use super::*;

    fn tree(content: &Content, id: &str) -> Tree {
        match content.feature(id) {
            Some(Feature::Tree(tree)) => tree.clone(),
            other => panic!("{id}: {other:?}"),
        }
    }

    fn trunk(form: &TreeForm) -> &Trunk {
        match &form.shape {
            TreeShape::Trunk(trunk) => trunk,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_fixture_trees_name_their_blocks_and_forms() {
        let spruce = tree(fixture(), "fixture:spruce");
        let log = [("wood", "fixture:spruce"), ("axis", "y")];
        assert_eq!(spruce.log, block_with("log", &log));
        assert_eq!(spruce.forms.len(), 1);
        assert_eq!(trunk(&spruce.forms[0]).top, Top::Spire);
        // With only trunks, every log and leaf is in the one state.
        assert_eq!(spruce.logs, [spruce.log]);
        assert_eq!(spruce.leaf_states, [spruce.leaves]);
        assert_eq!(spruce.reach(), 3);
        let oak = tree(fixture(), "fixture:oak");
        assert_eq!(oak.forms.len(), 2);
        assert_eq!(oak.reach(), 3);
    }

    /// A tree from a `test` mod, with `forms` in place of the forms.
    fn with_forms(forms: &str) -> Content {
        let text = format!(
            r#"{{
                type: "tree",
                log: {{ block: "fixture:log" }},
                leaves: {{ block: "fixture:leaves" }},
                forms: {forms},
            }}"#
        );
        Content::from_mods(test_mods(&[("features/mine.json5", &text)]))
    }

    /// A `block` feature is placed in the state it names, or with each
    /// value of its `random` properties, the others as it says.
    #[test]
    fn a_block_feature_takes_any_value_of_its_random_properties() {
        let bake = |text: &str| {
            let content = Content::from_mods(test_mods(&[("features/mine.json5", text)]));
            match content.feature("test:mine") {
                Some(Feature::Block(states)) => Ok(states.clone()),
                _ => Err(content.errors.join("\n")),
            }
        };
        let log = |axis: &str| block_with("log", &[("wood", "fixture:birch"), ("axis", axis)]);
        let birch = r#"type: "block", block: "fixture:log", properties: { wood: "fixture:birch" }"#;
        assert_eq!(bake(&format!("{{ {birch} }}")), Ok(vec![log("y")]));
        let mut any = bake(&format!(r#"{{ {birch}, random: ["axis"] }}"#)).unwrap();
        any.sort_unstable();
        let mut axes = ["x", "y", "z"].map(log);
        axes.sort_unstable();
        assert_eq!(any, axes);
        for (random, error) in [
            (r#"["facing"]"#, "has no property `facing`"),
            (
                r#"["wood"]"#,
                "`wood` is there twice, or in `properties` too",
            ),
            (r#"["axis", "axis"]"#, "`axis` is there twice"),
        ] {
            let errors = bake(&format!("{{ {birch}, random: {random} }}")).unwrap_err();
            assert!(errors.contains(error), "{random}: {errors}");
        }
    }

    /// The errors of a tree with these fields beside its `forms`.
    fn errors_with(fields: &str) -> Vec<String> {
        with_forms(&format!("[{{trunk:[3,5],crown:{{layers:[]}}}}], {fields}")).errors
    }

    #[test]
    fn felling_needs_a_tool_kind_and_a_cost_that_is_a_fraction() {
        for (felling, field) in [
            (r#"tool:"hand",cost:0.3"#, "`felling.tool` can't be `hand`"),
            (r#"tool:"axe ",cost:0.3"#, "`felling.tool`"),
            (r#"tool:"",cost:0.3"#, "`felling.tool`"),
            (r#"tool:"axe",cost:1.2"#, "`felling.cost`"),
            (r#"tool:"axe",cost:-0.1"#, "`felling.cost`"),
            (r#"tool:"axe",cost:NaN"#, "`felling.cost`"),
            (r#"tool:"axe""#, "`cost`"),
            (r#"cost:0.3"#, "`tool`"),
            (r#"tool:"axe",cost:0,min_hits:0"#, "`felling.min_hits`"),
            (r#"tool:"axe",cost:0,min_hits:101"#, "`felling.min_hits`"),
            (r#"tool:"axe",cost:0,wear:-1"#, "`felling.wear`"),
            (r#"tool:"axe",cost:0,wear:11"#, "`felling.wear`"),
            (r#"tool:"axe",cost:0,sneaking:"crouch""#, "crouch"),
        ] {
            let errors = errors_with(&format!("felling:{{{felling}}}"));
            assert!(
                (errors.iter()).any(|e| e.contains("features/mine.json5") && e.contains(field)),
                "{felling}: {errors:?}"
            );
        }
        assert_eq!(errors_with(r#"felling:{tool:"axe",cost:1}"#), [""; 0]);
    }

    #[test]
    fn a_tree_is_only_felled_and_only_decays_if_it_says_so() {
        let plain = tree(
            &with_forms("[{trunk:[3,5],crown:{layers:[]}}]"),
            "test:mine",
        );
        assert_eq!(plain.felling, None);
        assert_eq!(plain.leaf_decay, 0);
    }

    #[test]
    fn a_tree_says_what_fells_it_and_how_fast_it_decays() {
        for name in ["oak", "birch", "spruce"] {
            let tree = tree(fixture(), &format!("fixture:{name}"));
            let felling = tree.felling.expect("it's felled");
            // The rest as they are for a tree that doesn't say.
            let expected = Felling {
                tool: "axe".into(),
                cost: 0.3,
                sneaking: SneakingCutDef::Log,
                too_worn: TooWornDef::Log,
                logs: FelledLogsDef::All,
                min_hits: 2,
                wear: 1.0,
            };
            assert_eq!(felling, expected);
            assert_eq!(tree.leaf_decay, 60);
        }
    }

    #[test]
    fn a_tree_with_a_layered_crown_loads() {
        let content = with_forms(
            r#"[{ trunk: [3, 5], crown: { layers: [[-1, 2], [0, 1]] }, top: "cross" }]"#,
        );
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let mine = tree(&content, "test:mine");
        assert_eq!(
            trunk(&mine.forms[0]).crown,
            Crown::Layers(vec![(-1, 2), (0, 1)])
        );
        assert_eq!(mine.forms[0].weight, 1);
    }

    /// A tree with one form, `form`, beside a structure `bent`: a trunk
    /// that steps east and a branch west, on its side, with a leaf at its
    /// end and one over the trunk.
    fn shaped(form: &str, structure: &str) -> Content {
        let tree = format!(
            r#"{{ type: "tree", log: {{ block: "fixture:log" }}, leaves: {{ block: "fixture:leaves" }},
                forms: [{form}] }}"#
        );
        Content::from_mods(test_mods(&[
            ("features/mine.json5", &tree),
            ("structures/bent.json5", structure),
        ]))
    }

    const BENT: &str = r#"{
        key: { ".": "air", "|": "fixture:log[axis=y]", "-": "fixture:log[axis=x]",
               "o": "fixture:leaves" },
        layers: [["..|."], ["o-|."], ["  .|"], ["   o"]],
    }"#;

    #[test]
    fn a_tree_takes_its_shape_from_a_structure() {
        let content = shaped("{ structure: \"bent\", weight: 3 }", BENT);
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let mine = tree(&content, "test:mine");
        assert_eq!(mine.forms[0].weight, 3);
        let TreeShape::Structure(shape) = &mine.forms[0].shape else {
            panic!("{mine:?}");
        };
        // The root is the bottom layer's middle; air is left out.
        let log = |axis| {
            let log = content.block("fixture:log").unwrap();
            log.state(&[("axis", axis)]).unwrap()
        };
        let leaves = content.default_state("fixture:leaves").unwrap();
        let parts = [
            (IVec3::ZERO, log("y"), true),
            (IVec3::new(-2, 1, 0), leaves, false),
            (IVec3::new(-1, 1, 0), log("x"), true),
            (IVec3::new(0, 1, 0), log("y"), true),
            (IVec3::new(1, 2, 0), log("y"), true),
            (IVec3::new(1, 3, 0), leaves, false),
        ];
        assert_eq!(shape.turned[0], parts);
        let limbs = Limbs {
            height: 3,
            reach: 1,
            hold: 2,
        };
        assert_eq!(shape.limbs, limbs);
        assert_eq!(mine.reach(), 2);
        // Turned, east goes south, and a log on its side with it.
        assert_eq!(shape.turned.len(), 4);
        assert_eq!(shape.turned[1][2], (IVec3::new(0, 1, -1), log("z"), true));
        assert_eq!(shape.turned[1][4], (IVec3::new(0, 2, 1), log("y"), true));
        assert_eq!(shape.turned[2][2], (IVec3::new(1, 1, 0), log("x"), true));
        // Any of its blocks' states may be in it.
        assert_eq!(mine.logs.len(), 9);
        assert!(mine.logs.contains(&log("z")));

        let still = shaped("{ structure: \"bent\", root: [2, 0], turn: false }", BENT);
        let TreeShape::Structure(shape) = &tree(&still, "test:mine").forms[0].shape else {
            panic!();
        };
        assert_eq!(shape.turned, [parts]);
    }

    #[test]
    fn a_shape_that_isnt_a_tree_is_an_error() {
        let wide = r#"{ key: { "|": "fixture:log" }, layers: [["||||||||||||"]] }"#;
        let stone = r#"{ key: { "|": "fixture:log", "s": "fixture:stone" }, layers: [["s|"]] }"#;
        for (form, structure, error) in [
            (r#"{ structure: "gone" }"#, BENT, "there's no structure"),
            (
                r#"{ structure: "bent", root: [0, 0] }"#,
                BENT,
                "no log at its `root`",
            ),
            (
                r#"{ structure: "bent", root: [4, 0] }"#,
                BENT,
                "a `root` of [4, 0]",
            ),
            (
                r#"{ structure: "bent", weight: 0 }"#,
                BENT,
                "a `weight` of 0",
            ),
            (
                r#"{ structure: "bent", trunk: [1, 2] }"#,
                BENT,
                "has no `trunk`",
            ),
            (r#"{ structure: "bent" }"#, wide, ""),
            (
                r#"{ structure: "bent", root: [0, 0] }"#,
                wide,
                "reaches further than 8",
            ),
            (r#"{ structure: "bent" }"#, stone, "`fixture:stone`"),
            ("{ trunk: [1, 2] }", BENT, "missing field `crown`"),
            (
                "{ trunk: [1, 2], crown: { layers: [] }, turn: true }",
                BENT,
                "has no `turn`",
            ),
            ("{}", BENT, "a form needs"),
            ("{ structur: \"bent\" }", BENT, "structur"),
        ] {
            let errors = shaped(form, structure).errors;
            if error.is_empty() {
                assert!(errors.is_empty(), "{form}: {errors:?}");
            } else {
                assert!(
                    errors.iter().any(|e| e.contains(error)),
                    "{form}: {errors:?}"
                );
            }
        }
    }

    /// A form reaches as far as its widest layer or tier, and a top's
    /// cross reaches one out even over a crown that doesn't.
    #[test]
    fn a_form_reaches_as_far_as_its_leaves() {
        let content = with_forms(
            r#"[
                { trunk: [3, 5], crown: { layers: [[-1, 0]] }, top: "cross" },
                { trunk: [3, 5], crown: { layers: [[-1, 0]] } },
                { trunk: [3, 5], crown: { tiers: { lowest: [1, 2], widest: 2, wider_from: 4 } } },
            ]"#,
        );
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let reaches: Vec<i32> = tree(&content, "test:mine")
            .forms
            .iter()
            .map(TreeForm::reach)
            .collect();
        assert_eq!(reaches, [1, 0, 3]);
    }

    #[test]
    fn a_bad_tree_fails_naming_what_is_wrong() {
        for (forms, error) in [
            ("[]", "`forms` is empty: a tree needs a form"),
            (
                r#"[{ trunk: [5, 3], crown: { layers: [] } }]"#,
                "`forms` 1: `trunk` of 5 to 3: the first is the lowest",
            ),
            (
                r#"[{ trunk: [3, 5], crown: { layers: [[0, 9]] } }]"#,
                "`forms` 1: a layer's radius of 9: it's 0 to 8",
            ),
            (
                r#"[{ weight: 0, trunk: [3, 5], crown: { layers: [] } }]"#,
                "`forms` 1: a `weight` of 0",
            ),
            (
                r#"[{ trunk: [3, 5], crown: { tiers: { lowest: [1, 2], widest: 0 } } }]"#,
                "`forms` 1: `widest` of 0: it's 1 to 8",
            ),
            (
                r#"[{ trunk: [3, 5], crown: { tiers: { lowest: [1, 2], widest: 8, wider_from: 4 } } }]"#,
                "`forms` 1: `widest` of 8: it's 1 to 7",
            ),
            (
                r#"[{ trunk: [3, 5], crown: { tiers: { lowest: [2, 1], widest: 2 } } }]"#,
                "`forms` 1: `lowest` of 2 to 1: the first is the lowest",
            ),
            (
                r#"[{ trunk: [0, 5], crown: { layers: [] } }]"#,
                "`forms` 1: `trunk` of 0 to 5: it's within 1 to 64",
            ),
            (
                r#"[{ trunk: [3, 65], crown: { layers: [] } }]"#,
                "`forms` 1: `trunk` of 3 to 65: it's within 1 to 64",
            ),
            (
                r#"[{ trunk: [3, 5], crown: { layers: [[2147483647, 1]] } }]"#,
                "`forms` 1: a layer's `y` of 2147483647: it's -64 to 64",
            ),
        ] {
            let content = with_forms(forms);
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{forms}: {:#?}",
                content.errors
            );
            assert!(content.feature("test:mine").is_none());
        }
    }
}
