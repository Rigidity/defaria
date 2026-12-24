//! Terrain features as content: `features/<name>.json5`, things the
//! terrain generator puts in a planet's world, which its planet file names
//! (see "Features" in `docs/modding.md`): trees, which the server's
//! `worldgen::trees` grows, structures, which `worldgen::structures`
//! places, veins, which `worldgen::veins` puts in the ground, and pools,
//! which `worldgen::pools` sinks into it.

use super::{
    BlockState, Content, block_state, matcher,
    schema::{
        CrownDef, FeatureDef, FelledLogsDef, FellingDef, PoolDef, RockDef, RockFormDef,
        SneakingCutDef, StateDef, TooWornDef, TopDef, TreeDef, VeinDef,
    },
};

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
    /// One block state, placed on the ground.
    Block(BlockState),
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
    /// What closes it where the ground beside it isn't solid.
    pub rim: BlockState,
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
    pub turn: bool,
}

/// A tree feature: what it's made of and the forms it grows in.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    pub id: String,
    pub log: BlockState,
    pub leaves: BlockState,
    /// How its whole stem is cut at once, if it can be.
    pub felling: Option<Felling>,
    /// Ticks until its last unsupported leaves fall; zero keeps them.
    pub leaf_decay: u32,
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
    /// The trunk's height: from the first to the second, both included.
    pub trunk: (i32, i32),
    pub crown: Crown,
    pub top: Top,
}

impl TreeForm {
    /// The most blocks its leaves reach sideways from the trunk.
    pub fn reach(&self) -> i32 {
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

/// Bakes feature `id`, from mod `namespace`.
pub fn bake_feature(
    id: &str,
    def: &FeatureDef,
    namespace: &str,
    content: &Content,
) -> Result<Feature, String> {
    match def {
        FeatureDef::Tree(tree) => bake_tree(id, tree, namespace, content).map(Feature::Tree),
        FeatureDef::Block(state) => {
            block_state(&state.block, &state.properties, namespace, content).map(Feature::Block)
        }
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
    let forms = (def.forms.iter().enumerate())
        .map(|(i, form)| {
            let at = |error: String| format!("`forms` {}: {error}", i + 1);
            if form.weight == 0 {
                return Err(at("a `weight` of 0".into()));
            }
            let trunk = range(form.trunk, 1, MAX_TRUNK).map_err(|e| at(format!("`trunk` {e}")))?;
            let crown = match &form.crown {
                CrownDef::Layers(layers) => {
                    for &[y, radius] in layers {
                        if !(0..=MAX_TREE_REACH).contains(&radius) {
                            return Err(at(format!(
                                "a layer's radius of {radius}: it's 0 to {MAX_TREE_REACH}"
                            )));
                        }
                        if !(-MAX_TRUNK..=MAX_TRUNK).contains(&y) {
                            return Err(at(format!(
                                "a layer's `y` of {y}: it's -{MAX_TRUNK} to {MAX_TRUNK}"
                            )));
                        }
                    }
                    Crown::Layers(layers.iter().map(|&[y, radius]| (y, radius)).collect())
                }
                CrownDef::Tiers(tiers) => {
                    let lowest = range(tiers.lowest, 0, MAX_TRUNK)
                        .map_err(|e| at(format!("`lowest` {e}")))?;
                    let most = MAX_TREE_REACH - tiers.wider_from.is_some() as i32;
                    if !(1..=most).contains(&tiers.widest) {
                        return Err(at(format!(
                            "`widest` of {}: it's 1 to {most}",
                            tiers.widest
                        )));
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
            Ok(TreeForm {
                weight: form.weight.into(),
                trunk,
                crown,
                top,
            })
        })
        .collect::<Result<_, String>>()?;
    let felling = def.felling.as_ref().map(bake_felling).transpose()?;
    let script = (def.script.as_ref())
        .map(|script| super::qualify(script, namespace))
        .transpose()
        .map_err(|error| format!("`script`: {error}"))?;
    Ok(Tree {
        felling,
        leaf_decay: def.leaf_decay,
        script,
        id: id.into(),
        log: state("log", &def.log)?,
        leaves: state("leaves", &def.leaves)?,
        forms,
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

    #[test]
    fn the_fixture_trees_name_their_blocks_and_forms() {
        let spruce = tree(fixture(), "fixture:spruce");
        let log = [("wood", "fixture:spruce"), ("axis", "y")];
        assert_eq!(spruce.log, block_with("log", &log));
        assert_eq!(spruce.forms.len(), 1);
        assert_eq!(spruce.forms[0].top, Top::Spire);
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
        assert_eq!(mine.forms[0].crown, Crown::Layers(vec![(-1, 2), (0, 1)]));
        assert_eq!(mine.forms[0].weight, 1);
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
