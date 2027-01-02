//! Conduits in chunks that aren't loaded, which stay on their networks
//! (#127): a power line or pipe between two loaded areas keeps running
//! through the stretch between them that nobody is near.
//!
//! When a chunk with conduits unloads, they stay in [`Networks`]: their
//! states are kept here, and the networks read them from here where the
//! chunk would be. A chunk that only holds blocks the networks' conduits
//! are joined to (a machine's port) is known too, with no conduits, so
//! the conduit joined to it stays joined. What's in an unloaded chunk
//! takes no part (its machines' ports are only on the networks while
//! their block entities are loaded), and a network freezes only where a
//! conduit is joined into a chunk that isn't known. When a known chunk
//! loads, its conduits are evaluated again: the same conduits change
//! nothing, others are edits.
//!
//! Every conduit, loaded or not, is saved with the world in
//! `conduits.json5` (see `docs/world-format.md`) when the loaded chunks
//! are saved (autosaves and exits), with what fluid networks hold, and
//! read as the world opens, so a line between two loaders' patches works
//! before anyone goes near its middle. The chunks it lists are known
//! until they load. Those no loaded mod defines are on no network, but
//! are kept by name and written back, with what their network held, until
//! something is built in their place.

use std::{collections::VecDeque, io, path::Path};

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use defaria_core::{
    content::{BlockState, Content, Direction, StateName},
    fluid::FluidAmount,
    save::WorldFiles,
    world::{Chunk, ChunkCoord, ChunkMap, KeptVoxel},
};

use super::{Networks, spans::SpanEdits};
use crate::{
    fluid_network::pipes::is_fluid_conduit,
    save::chunk::StateNames,
    streaming::{ChunksSaving, WorldSource},
};

/// The file's name, in the world's folder.
pub const CONDUITS_FILE: &str = "conduits.json5";
/// The file format this build writes.
pub const CONDUITS_FORMAT: u32 = 2;

/// The conduits of the chunks that aren't loaded but are known, by chunk
/// coordinate: each conduit's state, by world position.
#[derive(Resource, Debug, Default)]
pub struct RememberedConduits {
    chunks: HashMap<IVec3, HashMap<IVec3, BlockState>>,
    /// Remembered conduits not on a network yet: those read as the world
    /// opened.
    pub(super) pending: Vec<IVec3>,
    /// What fluid networks held when the world was saved, each at one of
    /// its conduits, to give back once the network there is known.
    pub fluid: Vec<(IVec3, Vec<FluidAmount>)>,
    /// Conduits no loaded mod defines, on no network, to be written back.
    gone: Vec<(IVec3, String)>,
    /// Cables between conduits one of which no loaded mod defines, to be
    /// written back with them.
    gone_spans: Vec<(IVec3, IVec3)>,
}

impl RememberedConduits {
    /// Whether the chunk at `coord` is known, though not loaded.
    pub fn knows(&self, coord: IVec3) -> bool {
        self.chunks.contains_key(&coord)
    }

    /// What the networks see at `pos` in an unloaded chunk: `None` if its
    /// chunk isn't known; air where it's known and has no conduit.
    pub fn block(&self, pos: IVec3) -> Option<BlockState> {
        let conduits = self.chunks.get(&ChunkCoord::split(pos).0.0)?;
        Some(conduits.get(&pos).copied().unwrap_or(BlockState::AIR))
    }

    /// Whether the conduit at `pos` is remembered: in a known chunk that
    /// isn't loaded.
    pub fn has(&self, pos: IVec3) -> bool {
        (self.chunks.get(&ChunkCoord::split(pos).0.0)).is_some_and(|c| c.contains_key(&pos))
    }

    /// Whether a conduit no loaded mod defines was at `pos` when the
    /// conduits were last saved, though something may be built there now.
    pub fn had_missing(&self, pos: IVec3) -> bool {
        self.gone.iter().any(|(at, _)| *at == pos)
    }

    /// How many conduits are remembered.
    pub fn len(&self) -> usize {
        self.chunks.values().map(HashMap::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many chunks are known.
    pub fn chunks(&self) -> usize {
        self.chunks.len()
    }

    /// Remembers the chunk at `coord` with these conduits.
    pub(super) fn remember(&mut self, coord: IVec3, conduits: HashMap<IVec3, BlockState>) {
        self.chunks.insert(coord, conduits);
    }

    /// Every remembered conduit's position.
    pub fn positions(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.chunks
            .values()
            .flat_map(|conduits| conduits.keys().copied())
    }

    /// Forgets the chunk at `coord`, which has loaded: the conduits it
    /// had.
    pub(super) fn forget(&mut self, coord: IVec3) -> Vec<IVec3> {
        (self.chunks.remove(&coord)).map_or_else(Vec::new, |c| c.into_keys().collect())
    }

    /// Drops the conduits no mod defines but those `keep` says are still
    /// there. What a network of them held is saved at one of them: if
    /// that's dropped, it moves to the nearest left of the same block, or
    /// else to the nearest that may have been on the network with it, one
    /// that's a `pipe` now included. With none left it's lost.
    fn drop_gone(&mut self, keep: impl Fn(IVec3) -> bool, pipe: impl Fn(IVec3) -> bool) {
        let (left, dropped): (Vec<_>, Vec<_>) = std::mem::take(&mut self.gone)
            .into_iter()
            .partition(|(pos, _)| keep(*pos));
        self.gone = left;
        if dropped.is_empty() || self.fluid.is_empty() {
            return;
        }
        let block = |(pos, name): &(IVec3, String)| (*pos, StateName::id_of(name).to_owned());
        let left: HashMap<IVec3, String> = self.gone.iter().map(block).collect();
        let dropped: HashMap<IVec3, String> = dropped.iter().map(block).collect();
        // The nearest, outwards through what's dropped.
        let nearest = |from: IVec3, only: Option<&String>| {
            let is = |id: Option<&String>| id.is_some() && (only.is_none() || id == only);
            let mut seen = HashSet::from([from]);
            let mut next = VecDeque::from([from]);
            while let Some(pos) = next.pop_front() {
                if is(left.get(&pos)) || (only.is_none() && pipe(pos)) {
                    return Some(pos);
                }
                if is(dropped.get(&pos)) {
                    let around = Direction::ALL.map(|side| pos + side.normal());
                    next.extend(around.into_iter().filter(|&pos| seen.insert(pos)));
                }
            }
            None
        };
        self.fluid.retain_mut(|(at, held)| {
            let Some(id) = dropped.get(at) else {
                return true;
            };
            if let Some(pos) = nearest(*at, Some(id)).or_else(|| nearest(*at, None)) {
                *at = pos;
                return true;
            }
            let held: Vec<String> = (held.iter())
                .map(|held| format!("{} of {}", held.amount, held.fluid))
                .collect();
            let held = held.join(" and ");
            warn!("{held} is lost with the last of the `{id}` it was in, at {at}");
            false
        });
    }
}

/// Forgets an unloaded chunk at `coord`, as if it had never been loaded:
/// its conduits leave their networks on the next update, and a network
/// joined into it freezes. For tests of frozen networks, which only a
/// world whose networks' file is missing a chunk has otherwise.
#[cfg(any(test, feature = "test-support"))]
pub fn forget_unloaded(world: &mut World, coord: IVec3) {
    let mut remembered = world.resource_mut::<RememberedConduits>();
    let gone = remembered.forget(coord);
    remembered.pending.extend(gone);
}

/// `conduits.json5`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConduitsFile {
    format: u32,
    /// The block states conduits are in, by name.
    states: Vec<String>,
    /// Every conduit: x, y and z, then its index in `states`, four
    /// numbers each.
    conduits: Vec<i64>,
    /// Chunks with none, but blocks conduits are joined to: x, y and z of
    /// each, in chunks.
    #[serde(default)]
    joined: Vec<i32>,
    /// The cables strung between conduits: x, y and z of each end, six
    /// numbers each.
    #[serde(default)]
    spans: Vec<i32>,
    /// What each fluid network held, at one of its conduits.
    #[serde(default)]
    fluid: Vec<FluidEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FluidEntry {
    at: [i32; 3],
    held: Vec<FluidAmount>,
}

/// What a world's `conduits.json5` says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SavedConduits {
    pub conduits: Vec<(IVec3, BlockState)>,
    /// Chunks with no conduits that conduits are joined to.
    pub joined: Vec<IVec3>,
    /// The ends of each cable.
    pub spans: Vec<(IVec3, IVec3)>,
    pub fluid: Vec<(IVec3, Vec<FluidAmount>)>,
    /// Conduits no loaded mod defines, by the names they were saved under.
    pub gone: Vec<(IVec3, String)>,
}

/// Reads `conduits.json5` from `folder`: nothing if there's no file. A
/// file that can't be read, or is newer than this build, is an error.
/// States that aren't there any more are read as their block's default,
/// as chunks are (one of a material no mod defines as of its default one,
/// which is what's written back until its chunk loads), and conduits no
/// mod defines are kept by name.
fn read(folder: &Path, content: &Content, names: &StateNames) -> Result<SavedConduits, String> {
    let path = folder.join(CONDUITS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(default()),
        Err(error) => return Err(format!("can't read {}: {error}", path.display())),
    };
    let bad = |what: &str| format!("{}: {what}", path.display());
    let file: ConduitsFile = json5::from_str(&text).map_err(|error| bad(&error.to_string()))?;
    if file.format > CONDUITS_FORMAT {
        return Err(bad(&format!(
            "format {}, newer than this build's {CONDUITS_FORMAT}",
            file.format
        )));
    }
    if !file.conduits.len().is_multiple_of(4)
        || !file.joined.len().is_multiple_of(3)
        || !file.spans.len().is_multiple_of(6)
    {
        return Err(bad("`conduits`, `joined` or `spans` isn't whole entries"));
    }
    let states: Vec<BlockState> = file.states.iter().map(|name| names.state(name)).collect();
    let coord = |n: i64| i32::try_from(n).map_err(|_| bad("a position is out of range"));
    let mut saved = SavedConduits::default();
    for [x, y, z, state] in file.conduits.as_chunks::<4>().0 {
        let pos = IVec3::new(coord(*x)?, coord(*y)?, coord(*z)?);
        let (name, state) = usize::try_from(*state)
            .ok()
            .and_then(|index| Some((file.states.get(index)?, *states.get(index)?)))
            .ok_or_else(|| bad("a conduit's state isn't in `states`"))?;
        if content.conduit(state).is_some() {
            saved.conduits.push((pos, state));
        } else if names.is_gone(name) {
            saved.gone.push((pos, name.clone()));
        }
    }
    saved.joined = (file.joined.as_chunks::<3>().0.iter())
        .map(|&c| IVec3::from_array(c))
        .collect();
    saved.spans = (file.spans.as_chunks::<6>().0.iter())
        .map(|&[a, b, c, d, e, f]| (IVec3::new(a, b, c), IVec3::new(d, e, f)))
        .collect();
    saved.fluid = (file.fluid.into_iter())
        .map(|entry| (IVec3::from_array(entry.at), entry.held))
        .collect();
    Ok(saved)
}

/// Writes `saved`, with `files`, as the world in `folder`'s
/// `conduits.json5`.
fn write(files: &WorldFiles, folder: &Path, saved: &SavedConduits, names: &StateNames) {
    let known = (saved.conduits.iter()).map(|&(pos, state)| (pos, names.name(state)));
    let gone = (saved.gone.iter()).map(|(pos, name)| (*pos, name.as_str()));
    let mut conduits: Vec<(IVec3, &str)> = known.chain(gone).collect();
    conduits.sort_by_key(|(pos, _)| pos.to_array());
    let mut index: HashMap<&str, i64> = HashMap::new();
    let mut states = Vec::new();
    let mut flat = Vec::with_capacity(conduits.len() * 4);
    for (pos, name) in conduits {
        let at = *index.entry(name).or_insert_with(|| {
            states.push(name.to_owned());
            states.len() as i64 - 1
        });
        flat.extend([pos.x as i64, pos.y as i64, pos.z as i64, at]);
    }
    let mut joined = saved.joined.clone();
    joined.sort_by_key(|coord| coord.to_array());
    let mut spans = saved.spans.clone();
    spans.sort_by_key(|(a, b)| (a.to_array(), b.to_array()));
    let file = ConduitsFile {
        format: CONDUITS_FORMAT,
        states,
        conduits: flat,
        joined: joined.iter().flat_map(|c| c.to_array()).collect(),
        spans: (spans.iter())
            .flat_map(|(a, b)| [a.to_array(), b.to_array()])
            .flatten()
            .collect(),
        fluid: (saved.fluid.iter())
            .map(|(pos, held)| FluidEntry {
                at: pos.to_array(),
                held: held.clone(),
            })
            .collect(),
    };
    files.put_json5(
        folder.join(CONDUITS_FILE),
        "Every conduit of the world's networks, and what fluid networks hold; see docs/world-format.md.",
        &file,
    );
}

/// What fluid networks hold, put in by the fluid solver just before the
/// networks are saved ([`save_conduits`]), each at one of its conduits.
#[derive(Resource, Debug, Default)]
pub struct SavingFluid(pub Vec<(IVec3, Vec<FluidAmount>)>);

/// Use the same state names as the planet's chunks, built once when
/// the store opened even if it has no conduits.
fn conduit_file(source: &WorldSource) -> Option<(&Path, &StateNames)> {
    Some((source.folder.as_deref()?, &source.store.names))
}

/// Reads the world's remembered conduits as it opens: they join their
/// networks on the first update.
pub(super) fn open_conduits(
    source: Option<Res<WorldSource>>,
    content: Res<Content>,
    mut remembered: ResMut<RememberedConduits>,
    mut cables: ResMut<SpanEdits>,
) {
    let Some((folder, names)) = source.as_deref().and_then(conduit_file) else {
        return;
    };
    let saved = match read(folder, &content, names) {
        Ok(saved) => saved,
        Err(error) => {
            error!("{error}; networks start from the loaded chunks alone");
            return;
        }
    };
    let mut chunks: HashMap<IVec3, HashMap<IVec3, BlockState>> = HashMap::new();
    for coord in saved.joined {
        chunks.entry(coord).or_default();
    }
    for &(pos, state) in &saved.conduits {
        let coord = ChunkCoord::split(pos).0.0;
        chunks.entry(coord).or_default().insert(pos, state);
    }
    remembered.pending = saved.conduits.iter().map(|(pos, _)| *pos).collect();
    for (coord, conduits) in chunks {
        remembered.remember(coord, conduits);
    }
    remembered.fluid = saved.fluid;
    // Strung once their ends are on their networks.
    let gone: HashSet<IVec3> = saved.gone.iter().map(|(pos, _)| *pos).collect();
    for (a, b) in saved.spans {
        if gone.contains(&a) || gone.contains(&b) {
            remembered.gone_spans.push((a, b));
        } else {
            cables.string(a, b);
        }
    }
    remembered.gone = saved.gone;
}

/// When the loaded chunks are saved (an autosave, or the game exiting),
/// writes every conduit, loaded or remembered, with what fluid networks
/// hold. Those no mod defines are written back too, but where something
/// has been put in their place: with their mod back, their network is
/// remembered as it was, holding what it held.
pub fn save_conduits(
    saving: Option<Res<ChunksSaving>>,
    source: Option<Res<WorldSource>>,
    networks: Res<Networks>,
    mut remembered: ResMut<RememberedConduits>,
    mut fluid: ResMut<SavingFluid>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    files: Res<WorldFiles>,
) {
    let fluid = std::mem::take(&mut fluid.0);
    if !saving.is_some_and(|saving| saving.loaded) {
        return;
    }
    let remembered = remembered.bypass_change_detection();
    let Some((folder, names)) = source.as_deref().and_then(conduit_file) else {
        return;
    };
    let still_there = |pos| {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = map.get(coord).and_then(|chunk| chunks.get(chunk).ok());
        let kept = |chunk: &Chunk| chunk.kept_at(local).is_some_and(KeptVoxel::has_block);
        networks.at(pos).is_none() && chunk.is_none_or(kept)
    };
    let pipe = |pos| (networks.state(pos)).is_some_and(|state| is_fluid_conduit(&content, state));
    remembered.drop_gone(still_there, pipe);
    let conduits: Vec<(IVec3, BlockState)> = networks.states().collect();
    let with_conduits: HashSet<IVec3> = networks.chunks().collect();
    let mut joined: HashSet<IVec3> = HashSet::new();
    for (_, network) in networks.iter() {
        for port in network.ports() {
            let coord = ChunkCoord::split(port.pos).0.0;
            if !with_conduits.contains(&coord) {
                joined.insert(coord);
            }
        }
    }
    let mut spans: Vec<(IVec3, IVec3)> = networks.cables().collect();
    let left: HashSet<IVec3> = remembered.gone.iter().map(|(pos, _)| *pos).collect();
    let there = |pos: &IVec3| left.contains(pos) || networks.has(*pos);
    (remembered.gone_spans).retain(|(a, b)| there(a) && there(b));
    spans.extend(&remembered.gone_spans);
    let mut fluid_left = remembered.fluid.clone();
    fluid_left.extend(fluid);
    let saved = SavedConduits {
        conduits,
        joined: joined.into_iter().collect(),
        spans,
        fluid: fluid_left,
        gone: remembered.gone.clone(),
    };
    write(&files, folder, &saved, names);
}

#[cfg(test)]
mod tests;
