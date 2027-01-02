//! Cables strung through the air between conduits that hold them (a
//! conduit's `spans`): power poles. A cable joins its ends' networks as if
//! they touched ([`Networks::string`]); nothing collides with it, and only
//! what's in the way as it's strung matters, not what's built there later.
//!
//! - One that's placed, or that the land grew with, is strung to the
//!   nearest of each separate line in reach, so a row of them is a line
//!   and one put in a gap bridges it ([`string_new_poles`]).
//! - Stacked ones are a mast: its cables hang from the top one, and move
//!   up and down as it grows and shrinks.
//! - A wrench used on one and then on another strings or takes down the
//!   cable between them ([`use_pole`]).
//!
//! Each client is told of the cables with an end in a chunk it has
//! (`server::cables`).

use bevy::{ecs::system::SystemParam, math::DVec3, platform::collections::HashMap, prelude::*};

use super::{NetworkId, Networks, RememberedConduits};
use defaria_core::{
    block_edit::{WorldRay, raycast},
    content::{BlockBox, BlockState, Conduit, Content, Spans},
    world::{Chunk, ChunkCoord, ChunkMap, VoxelChanged},
};

/// Poles the land grew with, in chunks that loaded for the first time,
/// for [`string_new_poles`].
#[derive(Resource, Debug, Default)]
pub struct NewPoles(pub Vec<IVec3>);

/// The loaded blocks, to read beside the edits made to them (which
/// `Voxels` writes, so a system can't have both).
#[derive(SystemParam)]
pub(super) struct Blocks<'w, 's> {
    map: Res<'w, ChunkMap>,
    chunks: Query<'w, 's, &'static Chunk>,
}

impl Blocks<'_, '_> {
    fn get(&self, pos: IVec3) -> Option<BlockState> {
        let (coord, local) = ChunkCoord::split(pos);
        Some(self.chunks.get(self.map.get(coord)?).ok()?.at(local))
    }
}

/// Why no cable can be strung between two conduits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refused {
    /// One of them holds no cables, or they're of networks that don't join.
    DontJoin,
    /// They're this far apart, and it only reaches so far.
    TooFar { apart: f32, reach: u32 },
    /// The one here holds as many as it can.
    Full { pos: IVec3, most: u32 },
    /// This block's in the way.
    InTheWay(IVec3, BlockState),
}

/// The conduit at `pos` and the cables it may hold.
fn pole<'a>(networks: &Networks, content: &'a Content, pos: IVec3) -> Option<(&'a Conduit, Spans)> {
    let conduit = content.conduit(networks.state(pos)?)?;
    Some((conduit, conduit.spans?))
}

/// Where a cable hangs from at `pos`, in the world.
fn hangs_at(pos: IVec3, spans: &Spans) -> DVec3 {
    pos.as_dvec3() + spans.at.as_dvec3()
}

/// Whether a cable can be strung between the conduits at `a` and `b`, each
/// of which may have `spare` more than it holds now. What's in a chunk that
/// isn't loaded isn't known to be in the way.
pub fn can_string(
    networks: &Networks,
    content: &Content,
    voxel: impl Fn(IVec3) -> Option<BlockState>,
    a: IVec3,
    b: IVec3,
) -> Result<(), Refused> {
    let (Some((one, here)), Some((other, there))) =
        (pole(networks, content, a), pole(networks, content, b))
    else {
        return Err(Refused::DontJoin);
    };
    if a == b || !one.joins(other) {
        return Err(Refused::DontJoin);
    }
    let (from, to) = (hangs_at(a, &here), hangs_at(b, &there));
    let apart = from.distance(to) as f32;
    let reach = here.reach.min(there.reach);
    if apart > reach as f32 {
        return Err(Refused::TooFar { apart, reach });
    }
    for (pos, spans) in [(a, here), (b, there)] {
        if networks.spans(pos).len() >= spans.most as usize {
            return Err(Refused::Full {
                pos,
                most: spans.most,
            });
        }
    }
    let Ok(direction) = Dir3::new((to - from).as_vec3()) else {
        return Err(Refused::DontJoin);
    };
    let in_the_way = |pos: IVec3| {
        let solid = pos != a
            && pos != b
            && voxel(pos).is_some_and(|state| content.state(state).is_opaque());
        if solid { &[BlockBox::FULL][..] } else { &[] }
    };
    match raycast(WorldRay::new(from, direction), apart, in_the_way) {
        Some(hit) => Err(Refused::InTheWay(
            hit.block,
            voxel(hit.block).unwrap_or(BlockState::AIR),
        )),
        None => Ok(()),
    }
}

/// Whether the conduit at `pos` is the top of a mast: no other that holds
/// cables and joins it is on it.
fn is_top(networks: &Networks, content: &Content, pos: IVec3) -> bool {
    !on_mast(networks, content, pos, pos + IVec3::Y)
}

/// Whether the conduits at `a` and `b` (one on the other) are of one mast.
fn on_mast(networks: &Networks, content: &Content, a: IVec3, b: IVec3) -> bool {
    match (pole(networks, content, a), pole(networks, content, b)) {
        (Some((one, _)), Some((other, _))) => one.joins(other),
        _ => false,
    }
}

/// What's built that changes which poles there are: `before` and `after`
/// are the states a voxel had and has.
fn holds(content: &Content, state: BlockState) -> bool {
    (content.conduit(state)).is_some_and(|conduit| conduit.spans.is_some())
}

/// Before the networks lose a pole that's broken: if it was the top of a
/// mast, its cables go to the one under it, those that reach.
pub(super) fn lower_cables(
    mut edits: MessageReader<VoxelChanged>,
    content: Res<Content>,
    blocks: Blocks,
    mut networks: ResMut<Networks>,
) {
    for edit in edits.read() {
        if !holds(&content, edit.before) || holds(&content, edit.after) {
            continue;
        }
        let under = edit.pos - IVec3::Y;
        // (The networks still have the one that's gone.)
        if !on_mast(&networks, &content, edit.pos, under)
            || blocks
                .get(under)
                .is_none_or(|state| !holds(&content, state))
        {
            continue;
        }
        move_cables(&mut networks, &content, &blocks, edit.pos, under);
    }
}

/// Moves the cables of the conduit at `from` to the one at `to`, those
/// that can be strung there. Returns whether any were.
fn move_cables(
    networks: &mut ResMut<Networks>,
    content: &Content,
    blocks: &Blocks,
    from: IVec3,
    to: IVec3,
) -> bool {
    let ends = networks.spans(from).to_vec();
    let mut moved = false;
    for end in ends {
        // The cable it takes the place of makes room at the far end.
        let fits = match can_string(networks, content, |pos| blocks.get(pos), to, end) {
            Ok(()) => true,
            Err(Refused::Full { pos, .. }) => pos == end,
            Err(_) => false,
        };
        if fits {
            let networks = networks.bypass_change_detection();
            networks.unstring(from, end);
            networks.string(to, end);
            moved = true;
        }
    }
    moved
}

/// Strings poles that were just placed, or grew with the land: one on
/// another takes over its cables, and one that has none is strung to the
/// nearest of each separate line it reaches.
pub(super) fn string_new_poles(
    mut edits: MessageReader<VoxelChanged>,
    mut grown: ResMut<NewPoles>,
    content: Res<Content>,
    blocks: Blocks,
    remembered: Res<RememberedConduits>,
    mut networks: ResMut<Networks>,
) {
    let mut new: Vec<IVec3> = std::mem::take(&mut grown.bypass_change_detection().0);
    new.extend(
        (edits.read())
            .filter(|edit| holds(&content, edit.after) && !holds(&content, edit.before))
            .map(|edit| edit.pos),
    );
    if new.is_empty() {
        return;
    }
    new.sort_by_key(|pos| (pos.y, pos.x, pos.z));
    new.dedup();
    // Cables are strung on the next update: until then, the lines those
    // found here join count as one, and take up room at their ends.
    let mut joined = Joined::default();
    let mut strung: HashMap<IVec3, u32> = HashMap::new();
    for &pos in &new {
        let under = pos - IVec3::Y;
        if on_mast(&networks, &content, pos, under)
            && move_cables(&mut networks, &content, &blocks, under, pos)
        {
            continue;
        }
        if !is_top(&networks, &content, pos) || !networks.spans(pos).is_empty() {
            continue;
        }
        let Some((_, spans)) = pole(&networks, &content, pos) else {
            continue;
        };
        let here = hangs_at(pos, &spans);
        let reach = f64::from(spans.reach);
        let mut near: Vec<(f64, IVec3)> = (networks.poles())
            .filter(|&other| other != pos)
            // One that isn't loaded can't be seen to be free.
            .filter(|&other| blocks.get(other).is_some() || remembered.has(other))
            .map(|other| {
                (
                    here.distance_squared(other.as_dvec3() + DVec3::splat(0.5)),
                    other,
                )
            })
            .filter(|&(apart, _)| apart.sqrt() <= reach + 1.0)
            .collect();
        near.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.to_array().cmp(&b.1.to_array()))
        });
        for (_, other) in near {
            let (Some(own), Some(line)) = (networks.at(pos), networks.at(other)) else {
                continue;
            };
            if joined.find(own) == joined.find(line) || !is_top(&networks, &content, other) {
                continue;
            }
            let spare = |at: IVec3| {
                pole(&networks, &content, at).is_some_and(|(_, spans)| {
                    let more = strung.get(&at).copied().unwrap_or(0);
                    networks.spans(at).len() as u32 + more < spans.most
                })
            };
            if !spare(pos) || !spare(other) {
                continue;
            }
            if can_string(&networks, &content, |at| blocks.get(at), pos, other).is_ok() {
                networks.bypass_change_detection().string(pos, other);
                joined.join(own, line);
                *strung.entry(pos).or_default() += 1;
                *strung.entry(other).or_default() += 1;
            }
        }
    }
}

/// Which networks are about to be one.
#[derive(Default)]
struct Joined(HashMap<NetworkId, NetworkId>);

impl Joined {
    fn find(&self, mut id: NetworkId) -> NetworkId {
        while let Some(&next) = self.0.get(&id) {
            id = next;
        }
        id
    }

    fn join(&mut self, a: NetworkId, b: NetworkId) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0.insert(a, b);
        }
    }
}

/// What a wrench used on a pole came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Used {
    /// It's picked: the next pole used is strung to it.
    Picked,
    /// The picked one was used again: none is now.
    Dropped,
    Strung,
    TakenDown,
    Refused(Refused),
}

/// The pole a player has used a wrench on, to string to the next.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct PickedPole(pub Option<IVec3>);

/// A wrench used on the pole at `pos` by a player who has `picked` one
/// before or not: picks it, or strings or takes down the cable between the
/// two. The top of the mast that `pos` is part of stands for it.
pub fn use_pole(
    networks: &mut ResMut<Networks>,
    content: &Content,
    voxel: impl Fn(IVec3) -> Option<BlockState>,
    picked: &mut Option<IVec3>,
    pos: IVec3,
) -> Used {
    let top = |mut pos: IVec3, networks: &Networks| {
        while !is_top(networks, content, pos) {
            pos += IVec3::Y;
        }
        pos
    };
    let pos = top(pos, networks);
    // One that's gone since isn't picked any more.
    let from = (picked.take())
        .filter(|&from| pole(networks, content, from).is_some())
        .map(|from| top(from, networks));
    let Some(from) = from else {
        *picked = Some(pos);
        return Used::Picked;
    };
    if from == pos {
        return Used::Dropped;
    }
    if networks.spans(from).contains(&pos) {
        networks.bypass_change_detection().unstring(from, pos);
        return Used::TakenDown;
    }
    match can_string(networks, content, voxel, from, pos) {
        Ok(()) => {
            networks.bypass_change_detection().string(from, pos);
            Used::Strung
        }
        Err(why) => {
            // Still picked, to try a nearer one.
            *picked = Some(from);
            Used::Refused(why)
        }
    }
}

#[cfg(test)]
mod tests;
