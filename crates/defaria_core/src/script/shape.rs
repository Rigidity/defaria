//! Scripts that shape trees: a tree's form that names a `script` has its
//! `on_shape(tree)` say where every log and leaf goes.
//!
//! The terrain works the same tree out again for each chunk it reaches
//! into, on whichever thread is making that chunk, in whatever order, and
//! perhaps in another run of the game. So these scripts don't run in the
//! [`ScriptRuntime`](super::ScriptRuntime) with the rest: a [`ShapeScript`]
//! runs them in Luau states of its own, where all a script can see is the
//! tree it's given and random numbers from the world's seed.
//!
//! - Nothing carries over between calls: each runs the script (and what it
//!   requires) from its top, with globals of its own.
//! - What could tell one run or thread from another is left out: the
//!   world, the clock, `pcall` (which could catch running out of memory),
//!   and the addresses `tostring` gives tables.
//! - The budget is steps and memory, never time. How much memory a call
//!   uses depends a little on what ran in the state before, so there it may
//!   use only half as much. One that fails runs again in a new state, whose
//!   answer counts.
//!
//! What's left is `pairs` over a table whose keys are themselves tables or
//! functions, which Luau orders by address: [`ShapeScript::check`] grows
//! trees twice and says if they differ.

use std::{
    collections::BTreeSet,
    fmt,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use bevy::{log::error, math::IVec3, platform::collections::HashMap};
use mlua::{Lua, MultiValue, Table, UserData, UserDataFields, UserDataMethods, Value};

use super::{
    ScriptError, ScriptSources,
    api::{changed_state, position, vector},
    hook,
    runtime::script_error,
    sandbox::{self, Meter},
    source::ModScripts,
};
use crate::content::{
    Block, BlockState, Content, Limbs, MAX_TREE_REACH, MAX_TRUNK, ShapedPart, ShapedTree, Tree,
    TreeShape,
};

/// The steps one tree may take (see [`super::ScriptSettings`]): a few
/// milliseconds at the very most.
const STEPS: u64 = 50_000;
/// The memory one tree may take, in bytes. Nothing is collected while it's
/// shaped, so this bounds all it makes.
const MEMORY: usize = 2 << 20;
/// The memory one may take in a state that has shaped others. Past this it's
/// up to a new state, as the last of what fits depends a little on what ran
/// before.
const REUSED_MEMORY: usize = MEMORY / 2;
/// How much a state keeps before what's left over is collected.
const COLLECT_AT: usize = 1 << 20;
/// How many blocks the trees kept may have, so the chunks around one don't
/// each shape it: hundreds of trees, and a few megabytes.
const KEPT: usize = 128 << 10;
/// How many trees [`ShapeScript::check`] grows.
const CHECKED: u64 = 16;

/// A script that shapes a tree's form.
pub struct ShapeScript {
    /// The tree's id.
    tree: String,
    /// The script's id.
    script: String,
    /// The mod the script is in.
    scripts: ModScripts,
    sources: Arc<ScriptSources>,
    log: Palette,
    leaves: Palette,
    /// The states not in use, each with the script compiled. As many as
    /// have ever shaped trees at once.
    idle: Mutex<Vec<State>>,
    /// Trees shaped lately, by where they stand and their random numbers.
    kept: Mutex<Kept>,
    /// Whether it has failed, which is logged once.
    failed: AtomicBool,
    /// The files run so far: the script's, and those it requires.
    files: Mutex<BTreeSet<String>>,
    /// Whether [`Self::check`] has run, which finds most of its files.
    checked: AtomicBool,
}

/// What shaping a tree gave: none if its script failed.
type Shaped = Option<Arc<ShapedTree>>;

/// The trees kept: the newest, up to [`KEPT`] blocks, and as many before
/// them.
#[derive(Default)]
struct Kept {
    /// How many blocks `new` has, and one for each tree.
    blocks: usize,
    new: HashMap<(IVec3, u64), Shaped>,
    old: HashMap<(IVec3, u64), Shaped>,
}

impl Kept {
    fn get(&mut self, key: (IVec3, u64)) -> Option<Shaped> {
        if let Some(found) = self.new.get(&key) {
            return Some(found.clone());
        }
        let found = self.old.remove(&key)?;
        self.add(key, found.clone());
        Some(found)
    }

    fn add(&mut self, key: (IVec3, u64), shaped: Shaped) {
        if self.blocks >= KEPT {
            self.old = std::mem::take(&mut self.new);
            self.blocks = 0;
        }
        self.blocks += 1 + shaped.as_ref().map_or(0, |shaped| shaped.turned[0].len());
        self.new.insert(key, shaped);
    }
}

/// One of the tree's blocks: the state its feature says, and the block,
/// for the states a script asks for.
#[derive(Clone)]
struct Palette {
    state: BlockState,
    values: Vec<(String, String)>,
    block: Arc<Block>,
}

impl Palette {
    fn new(state: BlockState, content: &Content) -> Self {
        Self {
            state,
            values: content.state(state).values.clone(),
            block: Arc::new(content.block_of(state).clone()),
        }
    }

    /// Its state with `changes`, if any.
    fn with(&self, changes: Option<Table>) -> mlua::Result<BlockState> {
        match changes {
            None => Ok(self.state),
            Some(changes) => changed_state(&self.block, &self.values, &changes),
        }
    }
}

/// A Luau state trees are shaped in.
struct State {
    lua: Lua,
    meter: Arc<Meter>,
}

/// The tree a script is shaping, as it's handed it.
struct Shaping {
    id: String,
    pos: IVec3,
    log: Palette,
    leaves: Palette,
    /// By offset from the root. A log takes the place of leaves.
    parts: HashMap<IVec3, (BlockState, bool)>,
}

impl Shaping {
    fn put(&mut self, at: IVec3, changes: Option<Table>, log: bool) -> mlua::Result<()> {
        if at.x.abs().max(at.z.abs()) > MAX_TREE_REACH || !(0..MAX_TRUNK).contains(&at.y) {
            return Err(mlua::Error::runtime(format!(
                "({}, {}, {}) is out of a tree's reach: it's at most {MAX_TREE_REACH} blocks \
                 sideways from its root, and 0 to {} up",
                at.x,
                at.y,
                at.z,
                MAX_TRUNK - 1
            )));
        }
        let palette = if log { &self.log } else { &self.leaves };
        let part = (palette.with(changes)?, log);
        if log || !self.parts.get(&at).is_some_and(|&(_, log)| log) {
            self.parts.insert(at, part);
        }
        Ok(())
    }

    fn finish(self) -> mlua::Result<ShapedTree> {
        if !self.parts.get(&IVec3::ZERO).is_some_and(|&(_, log)| log) {
            return Err(mlua::Error::runtime(
                "the tree has no log at its root, `vector.zero`",
            ));
        }
        let mut parts: Vec<ShapedPart> = (self.parts.into_iter())
            .map(|(at, (state, log))| (at, state, log))
            .collect();
        // Hash maps come out in any order.
        parts.sort_unstable_by_key(|(at, ..)| (at.y, at.x, at.z));
        Ok(ShapedTree {
            limbs: Limbs::of(&parts),
            turned: vec![parts],
        })
    }
}

impl UserData for Shaping {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("id", |_, tree| Ok(tree.id.clone()));
        fields.add_field_method_get("pos", |_, tree| Ok(vector(tree.pos)));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        for (name, log) in [("log", true), ("leaves", false)] {
            methods.add_method_mut(name, move |lua, tree, (at, changes): (Value, _)| {
                let at = position(lua, MultiValue::from_vec(vec![at]))?;
                tree.put(at, changes, log)
            });
        }
    }
}

impl ShapeScript {
    /// Script `script` (its whole id), shaping tree `tree` of `log` and
    /// `leaves`, run from the mods `content` is made from.
    pub(crate) fn new(
        tree: &str,
        script: &str,
        log: BlockState,
        leaves: BlockState,
        content: &Content,
    ) -> Result<Self, String> {
        let sources = ScriptSources::from_mods(&content.sources);
        let scripts = (sources.mods.iter())
            .find(|scripts| scripts.scripts.iter().any(|id| id == script))
            .cloned()
            .ok_or_else(|| format!("there's no script `{script}`"))?;
        Ok(Self {
            tree: tree.into(),
            script: script.into(),
            scripts,
            sources: Arc::new(sources),
            log: Palette::new(log, content),
            leaves: Palette::new(leaves, content),
            idle: Mutex::default(),
            kept: Mutex::default(),
            failed: AtomicBool::new(false),
            files: Mutex::default(),
            checked: AtomicBool::new(false),
        })
    }

    /// The tree standing at `root`, its random numbers from `seed`: the
    /// same every time, on any thread. None if the script fails, which is
    /// logged the first time.
    pub fn shape(&self, root: IVec3, seed: u64) -> Option<Arc<ShapedTree>> {
        if let Some(kept) = locked(&self.kept).get((root, seed)) {
            return kept;
        }
        let shaped = match self.run(root, seed) {
            Ok(shaped) => Some(Arc::new(shaped)),
            Err(error) => {
                if !self.failed.swap(true, Ordering::Relaxed) {
                    error!("tree `{}` at {root} doesn't grow: {error}", self.tree);
                }
                None
            }
        };
        locked(&self.kept).add((root, seed), shaped.clone());
        shaped
    }

    /// Shapes a tree in a state that has shaped others, if there is one,
    /// or a new one where what it did there might not be what it always
    /// does.
    fn run(&self, root: IVec3, seed: u64) -> Result<ShapedTree, Box<ScriptError>> {
        let idle = locked(&self.idle).pop();
        if let Some(state) = idle
            && let Ok(shaped) = self.run_in(&state, root, seed, REUSED_MEMORY)
        {
            locked(&self.idle).push(state);
            return Ok(shaped);
        }
        let state = self.new_state()?;
        let shaped = self.run_in(&state, root, seed, MEMORY)?;
        locked(&self.idle).push(state);
        Ok(shaped)
    }

    fn new_state(&self) -> Result<State, Box<ScriptError>> {
        let meter = Arc::new(Meter::new(Duration::MAX));
        sandbox::new_shape_state(&self.scripts, self.sources.clone(), meter.clone())
            .map(|lua| State { lua, meter })
            .map_err(|error| self.error(&error, false))
    }

    /// Shapes a tree in `state`, with `memory` bytes to do it in.
    fn run_in(
        &self,
        state: &State,
        root: IVec3,
        seed: u64,
        memory: usize,
    ) -> Result<ShapedTree, Box<ScriptError>> {
        let State { lua, meter } = state;
        if lua.used_memory() > COLLECT_AT {
            let _ = lua.gc_collect();
        }
        // Collecting starts the collector again.
        lua.gc_stop();
        let _ = lua.set_memory_limit(lua.used_memory() + memory);
        meter.start(STEPS);
        let result = self.call(lua, root, seed);
        let _ = lua.set_memory_limit(0);
        // It may require some only for some trees.
        if let Ok(files) = sandbox::asked_files(lua, &self.sources) {
            locked(&self.files).extend(files);
        }
        result.map_err(|error| self.error(&error, meter.overran()))
    }

    fn call(&self, lua: &Lua, root: IVec3, seed: u64) -> mlua::Result<ShapedTree> {
        sandbox::forget_loaded(lua)?;
        let math: Table = lua.globals().get("math")?;
        // Luau's generator takes 32 bits.
        let seed = (seed ^ (seed >> 32)) as u32 as i32;
        math.get::<mlua::Function>("randomseed")?.call::<()>(seed)?;
        let env = sandbox::load(lua, &self.sources, &self.script)?;
        let Value::Function(on_shape) = env.raw_get(hook::ON_SHAPE)? else {
            return Err(mlua::Error::runtime(format!(
                "it has no `{}`, which shapes the tree",
                hook::ON_SHAPE
            )));
        };
        let tree = lua.create_userdata(Shaping {
            id: self.tree.clone(),
            pos: root,
            log: self.log.clone(),
            leaves: self.leaves.clone(),
            parts: HashMap::default(),
        })?;
        on_shape.call::<()>(&tree)?;
        tree.take::<Shaping>()?.finish()
    }

    fn error(&self, error: &mlua::Error, overran: bool) -> Box<ScriptError> {
        Box::new(script_error(
            &self.scripts.id,
            &self.script,
            Some(hook::ON_SHAPE),
            error,
            overran,
            MEMORY,
        ))
    }

    /// What's wrong with the script: why it fails, or that it makes
    /// different trees of the same numbers. It shapes a few trees, twice
    /// each, and the first again after the rest.
    pub fn check(&self) -> Option<String> {
        self.checked.store(true, Ordering::Relaxed);
        let trees = |state: &State| -> Result<Vec<ShapedTree>, Box<ScriptError>> {
            (0..CHECKED)
                .chain([0])
                .map(|i| {
                    let root = IVec3::new(i as i32 * 37 - 200, 30 + i as i32, i as i32 * 61);
                    self.run_in(state, root, i.wrapping_mul(0x9E37_79B9_7F4A_7C15), MEMORY)
                })
                .collect()
        };
        let both = || -> Result<bool, Box<ScriptError>> {
            // At once, so their tables are at different addresses.
            let (one, other) = (self.new_state()?, self.new_state()?);
            let (one, other) = (trees(&one)?, trees(&other)?);
            Ok(one == other && one.first() == one.last())
        };
        match both() {
            Ok(true) => None,
            Ok(false) => Some(format!(
                "{}: `{}` shapes different trees from the same random numbers, so they'd be cut \
                 off where chunks meet: don't go through a table whose keys are tables or \
                 functions with `pairs` or `for`",
                self.file(),
                hook::ON_SHAPE
            )),
            Err(error) => Some(error.to_string()),
        }
    }

    fn file(&self) -> &str {
        (self.sources.get(&self.script)).map_or(&self.script, |source| &source.file)
    }

    /// The files (asset paths) it's made of: its own, and those it has
    /// required so far, for a few trees at least.
    fn files(&self) -> BTreeSet<String> {
        if !self.checked.load(Ordering::Relaxed) {
            let _ = self.check();
        }
        let mut files = locked(&self.files).clone();
        files.insert(self.file().into());
        files
    }
}

/// Nothing is left half done by a panic while one of these is locked.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl fmt::Debug for ShapeScript {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("ShapeScript")
            .field("tree", &self.tree)
            .field("script", &self.script)
            .finish_non_exhaustive()
    }
}

/// The same script, for the same tree.
impl PartialEq for ShapeScript {
    fn eq(&self, other: &Self) -> bool {
        self.tree == other.tree
            && self.script == other.script
            && (self.log.state, self.leaves.state) == (other.log.state, other.leaves.state)
            && self.sources == other.sources
    }
}

/// The scripts that shape `content`'s trees.
fn shape_scripts(content: &Content) -> impl Iterator<Item = &ShapeScript> {
    (content.features.values())
        .filter_map(|feature| match feature {
            crate::content::Feature::Tree(Tree { forms, .. }) => Some(forms),
            _ => None,
        })
        .flatten()
        .filter_map(|form| match &form.shape {
            TreeShape::Script(script) => Some(&**script),
            _ => None,
        })
}

/// What's wrong with the scripts that shape `content`'s trees, for
/// `content-check` and the editor's check.
pub fn shape_errors(content: &Content) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    for error in shape_scripts(content).filter_map(ShapeScript::check) {
        if !errors.contains(&error) {
            errors.push(error);
        }
    }
    errors
}

/// The script files (asset paths) that shape `content`'s trees, as far as
/// they've been needed. The terrain keeps those it started with, so changing one
/// takes loading the content again.
pub fn shape_files(content: &Content) -> BTreeSet<String> {
    shape_scripts(content)
        .flat_map(ShapeScript::files)
        .collect()
}

#[cfg(test)]
mod tests;
