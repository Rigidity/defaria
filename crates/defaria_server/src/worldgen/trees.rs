//! Trees on the terrain's top: where they grow, and their shapes.
//!
//! The world is split into square cells (the planet's `trees.cell` blocks
//! across), and each cell grows at most one tree, somewhere inside it,
//! with a chance that comes from the forest noise: dense in forests, a tree
//! here and there elsewhere, none in clearings. Everything about a tree
//! (whether it grows, where, which tree, its form, its size and its
//! leaves) comes from the seed and its cell alone, so any chunk can work
//! out every tree that reaches into it, from the cells around it, without
//! the chunks around it: a tree split across a chunk border is the same
//! tree on both sides, whichever chunk is generated first.
//!
//! A tree reaches at most [`Trees::reach`] blocks sideways from its trunk.
//!
//! Which tree grows where follows the kinds noise, plus the ground's
//! height, until there are biomes. Each tree is a feature
//! (`features/` in a mod): its blocks and the forms it grows in.

use bevy::prelude::*;

use crate::worldgen::shape::{smoothstep, spline, stretched};
use crate::worldgen::spline::Spline;
use defaria_core::{
    content::{self, BlockState, Crown, Limbs, ShapedPart, Top, TreeForm, TreeShape, Trees, apart},
    perlin::{Perlin, splitmix64},
    player::START_POSITION,
};

/// A block of a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// The trunk, upright.
    Log,
    Leaves,
    /// A log in a state of its own: a branch on its side.
    LogIn(BlockState),
    /// Leaves in a state of their own.
    LeavesIn(BlockState),
}

impl Part {
    pub fn is_log(self) -> bool {
        matches!(self, Part::Log | Part::LogIn(_))
    }

    /// Its block, on `tree`.
    pub fn state(self, tree: &content::Tree) -> BlockState {
        match self {
            Part::Log => tree.log,
            Part::Leaves => tree.leaves,
            Part::LogIn(state) | Part::LeavesIn(state) => state,
        }
    }
}

/// One tree, standing on the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    /// The bottom of the trunk: the voxel just above the ground.
    pub root: IVec3,
    pub height: i32,
    /// Where its logs are, if it's a shaped tree.
    pub limbs: Option<Limbs>,
    /// Which of the planet's trees it is: where it is in the `grow` of
    /// its forests (counted on through the planet's and its biomes'
    /// forests, once the terrain has them).
    pub kind: usize,
    /// Its blocks, by world position: the trunk's once, and leaves once
    /// unless its form puts two layers in one place.
    pub parts: Vec<(IVec3, Part)>,
}

impl Tree {
    /// Tree `kind`, of `forms`, standing at `root`, its form, size and
    /// leaves from `rng`. None if its form's script fails.
    fn grow(root: IVec3, kind: usize, forms: &[TreeForm], rng: &mut u64) -> Option<Self> {
        let form = match &pick_form(forms, rng).shape {
            TreeShape::Trunk(form) => form,
            TreeShape::Structure(shaped) => {
                let turns = shaped.turned.len() as u64;
                let turned = if turns > 1 { below(rng, turns) } else { 0 };
                let parts = &shaped.turned[turned as usize];
                return Some(Self::shaped(root, kind, parts, shaped.limbs));
            }
            TreeShape::Script(script) => {
                let shaped = script.shape(root, splitmix64(rng))?;
                return Some(Self::shaped(root, kind, &shaped.turned[0], shaped.limbs));
            }
        };
        let mut parts = Vec::new();
        let trunk = between(rng, form.trunk.0, form.trunk.1);
        match &form.crown {
            Crown::Layers(layers) => {
                for &(y, radius) in layers {
                    layer(&mut parts, rng, trunk + y, radius);
                }
            }
            Crown::Tiers {
                lowest,
                widest,
                wider_from,
            } => {
                let widest = widest + wider_from.is_some_and(|tall| trunk >= tall) as i32;
                let bottom = between(rng, lowest.0, lowest.1);
                tiers(&mut parts, rng, bottom, trunk, widest);
            }
        }
        match form.top {
            Top::None => {}
            Top::Cross => cross(&mut parts, trunk),
            Top::Spire => {
                cross(&mut parts, trunk);
                parts.push((IVec3::new(0, trunk + 1, 0), Part::Leaves));
            }
        }
        // The trunk takes the place of any leaves in its way. Leaves a form
        // puts in one place twice (two layers at one height) are harmless:
        // the second never ranks above the first where it's planted.
        parts.retain(|(pos, _)| pos.x != 0 || pos.z != 0 || pos.y >= trunk);
        parts.extend((0..trunk).map(|y| (IVec3::new(0, y, 0), Part::Log)));
        for (pos, _) in &mut parts {
            *pos += root;
        }
        Some(Self {
            root,
            kind,
            parts,
            height: trunk,
            limbs: None,
        })
    }

    /// Tree `kind`, standing at `root`, whose blocks are `parts`, from the
    /// root.
    fn shaped(root: IVec3, kind: usize, parts: &[ShapedPart], limbs: Limbs) -> Self {
        let parts = parts.iter().map(|&(pos, state, log)| {
            let part = if log {
                Part::LogIn(state)
            } else {
                Part::LeavesIn(state)
            };
            (root + pos, part)
        });
        Self {
            root,
            kind,
            parts: parts.collect(),
            height: limbs.height,
            limbs: Some(limbs),
        }
    }

    /// Leaves out the leaves of a shaped tree that none of its logs would
    /// hold, as those near them have no room (`stands`), such as a branch
    /// that ends in a hillside or a rock: they'd decay as soon as they loaded.
    pub fn shed(&mut self, stands: impl Fn(IVec3) -> bool) {
        let Some(limbs) = self.limbs else { return };
        let (logs, buried): (Vec<IVec3>, Vec<IVec3>) = (self.parts.iter())
            .filter(|(_, part)| part.is_log())
            .map(|(pos, _)| *pos)
            .partition(|&log| stands(log));
        if buried.is_empty() {
            return;
        }
        self.parts.retain(|(pos, part)| {
            part.is_log() || (logs.iter()).any(|log| apart(*log, *pos) <= limbs.hold.into())
        });
    }

    pub fn stem(&self, feature: &str) -> defaria_core::world::Stem {
        defaria_core::world::Stem {
            feature: feature.into(),
            root: self.root,
            height: self.height,
            hold: self.limbs.map_or(0, |limbs| limbs.hold),
            reach: self.limbs.map_or(0, |limbs| limbs.reach),
            grown_at: None,
        }
    }

    /// The height of its highest block.
    pub fn top(&self) -> i32 {
        self.parts
            .iter()
            .map(|(pos, _)| pos.y)
            .max()
            .unwrap_or(self.root.y)
    }
}

/// The blocks of tree feature `tree` grown from `root` (the voxel just
/// above the ground), as the terrain grows it: its form, size and leaves
/// from `rng`. Each block says whether it's a log. None if its form's
/// script fails. For scripts growing one (`world.place_feature`).
pub fn grow_feature(
    root: IVec3,
    tree: &content::Tree,
    rng: &mut u64,
) -> Option<(defaria_core::world::Stem, Vec<ShapedPart>)> {
    let grown = Tree::grow(root, 0, &tree.forms, rng)?;
    let stem = grown.stem(&tree.id);
    let blocks = grown
        .parts
        .into_iter()
        .map(|(pos, part)| (pos, part.state(tree), part.is_log()))
        .collect();
    Some((stem, blocks))
}

/// One of `forms`, by their weights. With one form, no random number is
/// drawn.
fn pick_form<'a>(forms: &'a [TreeForm], rng: &mut u64) -> &'a TreeForm {
    if forms.len() == 1 {
        return &forms[0];
    }
    let total = forms.iter().map(|form| form.weight).sum();
    let mut pick = below(rng, total);
    for form in forms {
        if pick < form.weight {
            return form;
        }
        pick -= form.weight;
    }
    unreachable!("the pick is below the total")
}

/// A random number below `n`.
fn below(rng: &mut u64, n: u64) -> u64 {
    splitmix64(rng) % n
}

/// A random number from `low` to `high`, both included.
fn between(rng: &mut u64, low: i32, high: i32) -> i32 {
    low + below(rng, (high - low + 1) as u64) as i32
}

/// Adds a layer of leaves at height `y` (from the root), `radius` blocks
/// out from the trunk, with its corners rounded off. At radius 1 and 2, each
/// corner is kept or not at random, so crowns aren't all the same.
fn layer(parts: &mut Vec<(IVec3, Part)>, rng: &mut u64, y: i32, radius: i32) {
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            let corner = dx.abs() == radius && dz.abs() == radius;
            let keep = if corner && (1..=2).contains(&radius) {
                below(rng, 2) == 0
            } else {
                dx * dx + dz * dz <= radius * radius + 1
            };
            if keep {
                parts.push((IVec3::new(dx, y, dz), Part::Leaves));
            }
        }
    }
}

/// Adds a cross of five leaves at height `y`, the top of most crowns.
fn cross(parts: &mut Vec<(IVec3, Part)>, y: i32) {
    for (dx, dz) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
        parts.push((IVec3::new(dx, y, dz), Part::Leaves));
    }
}

/// Adds a cone of tiers from `bottom` up to just under `trunk`, wider and
/// narrower in turn going down, at most `widest` out.
fn tiers(parts: &mut Vec<(IVec3, Part)>, rng: &mut u64, bottom: i32, trunk: i32, widest: i32) {
    for (i, y) in (bottom..trunk).rev().enumerate() {
        let i = i as i32;
        let radius = ((i + 2) / 2).min(widest) - i % 2;
        if radius > 0 {
            layer(parts, rng, y, radius);
        }
    }
}

/// Where trees grow, from the seed and the planet's trees.
pub struct Forests {
    seed: u64,
    density: Perlin,
    shapes: Perlin,
    /// The forest noise to the chance a cell grows a tree.
    chance: Spline,
    /// The height of the ground where the noise is 0, for leaning to some
    /// trees higher up.
    base_height: f32,
    /// How far any tree reaches sideways from its trunk.
    reach: i32,
    trees: Trees,
}

impl Forests {
    pub fn new(seed: u64, base_height: f32, trees: Trees) -> Self {
        Self {
            seed: seed ^ 0x7EE5_F0E5,
            density: Perlin::new(seed ^ 0xF0E5_7000),
            shapes: Perlin::new(seed ^ 0x3D0D_5000),
            chance: spline(&trees.chance),
            base_height,
            reach: trees.reach(),
            trees,
        }
    }

    /// The chance that a cell around column `(x, z)` grows a tree.
    fn density(&self, x: i32, z: i32) -> f32 {
        let (x, z) = (x as f32 + 0.5, z as f32 + 0.5);
        let forest = stretched(&self.density, self.trees.forests, x, z);
        let chance = self.chance.at(forest);
        let clearing = self.trees.clearing.map_or(1.0, |clearing| {
            let start = (x - START_POSITION.x).hypot(z - START_POSITION.z);
            smoothstep(clearing.radius, clearing.radius + clearing.edge, start)
        });
        chance * clearing
    }

    /// Which tree, standing on ground `height` high at `(x, z)`, it is,
    /// if any is picked there.
    fn kind(&self, x: i32, z: i32, height: i32, rng: &mut u64) -> Option<usize> {
        let grow = &self.trees.grow;
        if self.trees.strays > 0 && below(rng, self.trees.strays) == 0 {
            return Some(below(rng, grow.len() as u64) as usize);
        }
        let pick = self.pick(x, z, height);
        grow.iter()
            .position(|grow| (grow.from..grow.to).contains(&pick))
    }

    /// The number trees are picked by at `(x, z)`, on ground `height` high:
    /// the kinds noise, and more the higher it is.
    pub fn pick(&self, x: i32, z: i32, height: i32) -> f32 {
        let altitude = (height as f32 - self.base_height) / self.trees.altitude;
        stretched(&self.shapes, self.trees.kinds, x as f32, z as f32) + altitude
    }

    /// Where in `cell` a tree grows, if one does, and the random numbers
    /// the rest of it comes from.
    fn sprout(&self, cell: IVec2) -> Option<(IVec2, u64)> {
        let size = self.trees.cell;
        let mut rng = self.seed ^ (cell.x as u32 as u64) << 32 ^ cell.y as u32 as u64;
        let chance = below(&mut rng, 1 << 16) as f32 / (1 << 16) as f32;
        // Anywhere in the cell but its first row and column, so there's
        // always a column between two cells' trunks.
        let x = cell.x * size + between(&mut rng, 1, size - 1);
        let z = cell.y * size + between(&mut rng, 1, size - 1);
        (chance < self.density(x, z)).then_some((IVec2::new(x, z), rng))
    }

    /// Sample the planting cell at the centre of a distant column. Use
    /// the same seed and species selection without building any branches.
    pub(super) fn canopy(&self, centre: IVec2, height: i32, size: i32) -> Option<BlockState> {
        let (at, mut rng) = self.sprout(centre.div_euclid(IVec2::splat(self.trees.cell)))?;
        if (at - centre + size / 2).as_uvec2().max_element() >= size as u32 {
            return None;
        }
        let kind = self.kind(at.x, at.y, height, &mut rng)?;
        let tree = &self.trees.grow[kind].tree;
        // A small shrub would grow to fill an entire cell.
        (tree.reach() * 4 >= size).then_some(tree.leaves)
    }

    /// The tree rooted at `at`, sprouted with `rng`, if the ground there is
    /// the top. `top` is the height of the ground in a column, if it's
    /// the top, which is all trees grow on.
    fn grow(
        &self,
        at: IVec2,
        mut rng: u64,
        top: &impl Fn(i32, i32) -> Option<i32>,
    ) -> Option<Tree> {
        let height = top(at.x, at.y)?;
        let kind = self.kind(at.x, at.y, height, &mut rng)?;
        let forms = &self.trees.grow[kind].tree.forms;
        Tree::grow(IVec3::new(at.x, height, at.y), kind, forms, &mut rng)
    }

    /// Every tree that reaches into the columns from `min` to `max` (both
    /// included), in the same order whatever the area: by cell, `x` then
    /// `z`. `top` is the height of the ground in a column, if it's the
    /// top.
    pub fn reaching(
        &self,
        min: IVec2,
        max: IVec2,
        top: impl Fn(i32, i32) -> Option<i32>,
    ) -> Vec<Tree> {
        let reach = self.reach;
        let cell = IVec2::splat(self.trees.cell);
        let low = (min - reach).div_euclid(cell);
        let high = (max + reach).div_euclid(cell);
        let mut trees = Vec::new();
        for cx in low.x..=high.x {
            for cz in low.y..=high.y {
                let Some((at, rng)) = self.sprout(IVec2::new(cx, cz)) else {
                    continue;
                };
                let reaches = (at + reach).cmpge(min).all() && (at - reach).cmple(max).all();
                if let Some(tree) = reaches.then(|| self.grow(at, rng, &top)).flatten() {
                    trees.push(tree);
                }
            }
        }
        trees
    }
}

#[cfg(test)]
mod tests {
    use bevy::platform::collections::HashSet;

    use super::*;
    use defaria_core::content::fixture;

    const BROAD: &str = "fixture:oak";
    const SLENDER: &str = "fixture:birch";
    const CONIFER: &str = "fixture:spruce";

    /// The fixture planet's trees.
    fn planet_trees() -> Trees {
        fixture().planet().unwrap().trees.clone().unwrap()
    }

    fn forests(seed: u64) -> Forests {
        Forests::new(seed, 22.0, planet_trees())
    }

    /// Many trees of tree feature `id`, each from its own random numbers.
    fn grown(id: &str) -> Vec<Tree> {
        let trees = planet_trees();
        let kind = trees.grow.iter().position(|g| g.tree.id == id).unwrap();
        let forms = &trees.grow[kind].tree.forms;
        (0..500)
            .map(|i| Tree::grow(IVec3::new(0, 30, 0), kind, forms, &mut (i * 7919)).unwrap())
            .collect()
    }

    /// Every tree is a trunk of logs straight up from its root with leaves
    /// around and above it, inside the reach every chunk looks for trees
    /// in, each block once.
    #[test]
    fn trees_are_trunks_with_crowns_inside_their_bounds() {
        let reach = planet_trees().reach();
        for shape in [BROAD, SLENDER, CONIFER] {
            for tree in grown(shape) {
                let mut seen = HashSet::new();
                for &(pos, part) in &tree.parts {
                    assert!(seen.insert(pos), "{pos} twice in {tree:?}");
                    let offset = pos - tree.root;
                    assert!(
                        offset.x.abs() <= reach && offset.z.abs() <= reach,
                        "{offset}"
                    );
                    assert!((0..12).contains(&offset.y), "{offset}");
                    match part {
                        Part::Log => assert_eq!(offset.xz(), IVec2::ZERO, "a branch at {offset}"),
                        // Conifers' lowest tier is high enough to walk under.
                        Part::Leaves if shape == CONIFER => {
                            assert!(offset.y >= 3, "{offset}")
                        }
                        Part::Leaves => {}
                        shaped => panic!("{shaped:?} in a tree with a trunk"),
                    }
                }
                let trunk = tree.parts.iter().filter(|(_, p)| *p == Part::Log).count() as i32;
                for y in 0..trunk {
                    assert!(seen.contains(&(tree.root + IVec3::Y * y)));
                }
                let leaves = tree.parts.len() as i32 - trunk;
                assert!(leaves >= 15, "{shape} with {leaves} leaves");
                // Leaves above the trunk, so it doesn't poke out.
                assert!(tree.top() >= tree.root.y + trunk, "{shape} pokes out");
            }
        }
    }

    /// Trees with trunks are the ones they've always been, block for block:
    /// changing one here changes the land of every world.
    #[test]
    fn trunks_grow_as_they_always_have() {
        let digest = |id| {
            let mut digest = 0xCBF2_9CE4_8422_2325_u64;
            for tree in grown(id) {
                assert!(tree.limbs.is_none());
                for (pos, part) in tree.parts {
                    for n in [pos.x, pos.y, pos.z, i32::from(part.is_log())] {
                        digest = (digest ^ n as u32 as u64).wrapping_mul(0x100_0000_01B3);
                    }
                }
            }
            digest
        };
        assert_eq!(
            [BROAD, SLENDER, CONIFER].map(digest),
            [
                5466177015469592835,
                16922188096051419026,
                11346321150544672779
            ]
        );
    }

    /// Conifers are the tallest, slender trees slimmer than broad ones, and each shape
    /// comes in several sizes.
    #[test]
    fn each_shape_is_its_own() {
        let stats = |shape| {
            let trees = grown(shape);
            let heights: HashSet<i32> = trees.iter().map(|t| t.top() - t.root.y + 1).collect();
            let height = heights.iter().sum::<i32>() as f32 / heights.len() as f32;
            let width = trees
                .iter()
                .map(|t| {
                    t.parts
                        .iter()
                        .map(|(p, _)| (p.x - t.root.x).abs())
                        .max()
                        .unwrap()
                })
                .max()
                .unwrap();
            let leaves =
                trees.iter().map(|t| t.parts.len()).sum::<usize>() as f32 / trees.len() as f32;
            (heights.len(), height, width, leaves)
        };
        let (broad_sizes, broad_height, broad_width, broad_leaves) = stats(BROAD);
        let (slender_sizes, slender_height, slender_width, slender_leaves) = stats(SLENDER);
        let (conifer_sizes, conifer_height, _, _) = stats(CONIFER);
        assert!(broad_sizes >= 3 && slender_sizes >= 3 && conifer_sizes >= 4);
        assert!(conifer_height > broad_height && conifer_height > slender_height);
        assert!(
            slender_width < broad_width,
            "slender {slender_width}, broad {broad_width}"
        );
        assert!(slender_leaves < broad_leaves);
    }

    /// The same seed grows the same trees, a different one others.
    #[test]
    fn trees_come_from_the_seed() {
        let flat = |_: i32, _: i32| Some(30);
        let area = (IVec2::splat(-200), IVec2::splat(200));
        let a = forests(1).reaching(area.0, area.1, flat);
        let b = forests(1).reaching(area.0, area.1, flat);
        let c = forests(2).reaching(area.0, area.1, flat);
        assert!(a.len() > 50, "only {} trees", a.len());
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    /// Trees grow only where the ground is grass, and every tree that
    /// reaches an area is found, however big the area asked about.
    #[test]
    fn trees_grow_only_where_asked_and_reach_every_area() {
        let forests = forests(5);
        // Grass only east of x = 300.
        let grass = |x: i32, _: i32| (x >= 300).then_some(30);
        let wide = forests.reaching(IVec2::new(250, -100), IVec2::new(400, 100), grass);
        assert!(wide.iter().all(|t| t.root.x >= 300));
        assert!(!wide.is_empty());
        // Asking column by column finds the same trees.
        for x in 250..=400 {
            for z in (-100..=100).step_by(7) {
                let column = IVec2::new(x, z);
                let here = forests.reaching(column, column, grass);
                let expected: Vec<_> = wide
                    .iter()
                    .filter(|t| (t.root.xz() - column).abs().max_element() <= forests.reach)
                    .collect();
                assert_eq!(here.iter().collect::<Vec<_>>(), expected, "at {column}");
            }
        }
    }
}
