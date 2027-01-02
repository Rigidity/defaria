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

/// How many more cables conduits are about to have (fewer, below 0), once
/// the networks are next updated.
#[derive(Debug, Default)]
pub struct Pending(HashMap<IVec3, i32>);

impl Pending {
    fn add(&mut self, [a, b]: [IVec3; 2], more: i32) {
        *self.0.entry(a).or_default() += more;
        *self.0.entry(b).or_default() += more;
    }

    /// How many cables the conduit at `pos` will hold.
    fn cables(&self, networks: &Networks, pos: IVec3) -> u32 {
        let more = self.0.get(&pos).copied().unwrap_or(0);
        (networks.spans(pos).len() as u32).saturating_add_signed(more)
    }
}

/// Whether a cable can be strung between the conduits at `a` and `b`, once
/// what's `pending` is done. What's in a chunk that isn't loaded isn't known
/// to be in the way.
pub fn can_string(
    networks: &Networks,
    pending: &Pending,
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
    let (from, to) = (here.hangs_at(a), there.hangs_at(b));
    let apart = from.distance(to) as f32;
    let reach = here.reach_to(&there);
    if apart > reach as f32 {
        return Err(Refused::TooFar { apart, reach });
    }
    for (pos, spans) in [(a, here), (b, there)] {
        if pending.cables(networks, pos) >= spans.most {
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
    let states = networks.state(a).zip(networks.state(b));
    states.is_some_and(|(a, b)| content.same_mast(a, b))
}

/// The conduits under the one at `pos` on its mast, from the top down.
fn under(networks: &Networks, content: &Content, pos: IVec3) -> Vec<IVec3> {
    let down = |pos: &IVec3| {
        let under = *pos - IVec3::Y;
        on_mast(networks, content, *pos, under).then_some(under)
    };
    std::iter::successors(down(&pos), down).collect()
}

/// Whether `state` holds cables.
fn holds(content: &Content, state: BlockState) -> bool {
    content.spans(state).is_some()
}

/// Whether the conduit at `pos` is on a mast with no cables at all.
pub fn has_no_cables(networks: &Networks, content: &Content, pos: IVec3) -> bool {
    let top = content.mast_top(pos, |at| networks.state(at));
    pole(networks, content, pos).is_some()
        && std::iter::once(top)
            .chain(under(networks, content, top))
            .all(|pos| networks.spans(pos).is_empty())
}

/// Before the networks lose a pole that's broken: if it was the top of a
/// mast, its cables go to the highest left under it, those that reach.
pub(super) fn lower_cables(
    mut edits: MessageReader<VoxelChanged>,
    content: Res<Content>,
    blocks: Blocks,
    mut networks: ResMut<Networks>,
) {
    let mut pending = Pending::default();
    for edit in edits.read() {
        if !holds(&content, edit.before) || holds(&content, edit.after) {
            continue;
        }
        // (The networks still have those that are gone.)
        let left = under(&networks, &content, edit.pos)
            .into_iter()
            .find(|&pos| blocks.get(pos).is_some_and(|state| holds(&content, state)));
        if let Some(to) = left {
            move_cables(&mut networks, &mut pending, &content, &blocks, edit.pos, to);
        }
    }
}

/// Moves the cables of the conduit at `from` to the one at `to`, those
/// that can be strung there. Returns whether any were.
fn move_cables(
    networks: &mut ResMut<Networks>,
    pending: &mut Pending,
    content: &Content,
    blocks: &Blocks,
    from: IVec3,
    to: IVec3,
) -> bool {
    let ends = networks.spans(from).to_vec();
    let mut moved = false;
    for end in ends {
        // The cable it takes the place of makes room at the far end.
        pending.add([from, end], -1);
        if can_string(networks, pending, content, |pos| blocks.get(pos), to, end).is_ok() {
            let networks = networks.bypass_change_detection();
            networks.unstring(from, end);
            networks.string(to, end);
            pending.add([to, end], 1);
            moved = true;
        } else {
            pending.add([from, end], 1);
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
    let mut pending = Pending::default();
    for &pos in &new {
        if !is_top(&networks, &content, pos) || !networks.spans(pos).is_empty() {
            continue;
        }
        let mut took_over = false;
        for under in under(&networks, &content, pos) {
            took_over |= move_cables(&mut networks, &mut pending, &content, &blocks, under, pos);
        }
        if took_over {
            continue;
        }
        let Some((_, spans)) = pole(&networks, &content, pos) else {
            continue;
        };
        let here = spans.hangs_at(pos);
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
            let voxel = |at| blocks.get(at);
            if can_string(&networks, &pending, &content, voxel, pos, other).is_ok() {
                networks.bypass_change_detection().string(pos, other);
                joined.join(own, line);
                pending.add([pos, other], 1);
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
    /// It's too far from the one picked before, so it's picked instead.
    PickedInstead {
        apart: f32,
        reach: u32,
    },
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
/// two. The top of the mast that `pos` is part of stands for it, but a
/// cable left lower down, where it still reached, comes down too.
pub fn use_pole(
    networks: &mut ResMut<Networks>,
    content: &Content,
    voxel: impl Fn(IVec3) -> Option<BlockState>,
    picked: &mut Option<IVec3>,
    pos: IVec3,
) -> Used {
    let top = |pos: IVec3, networks: &Networks| content.mast_top(pos, |at| networks.state(at));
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
    let mast = |top: IVec3| -> Vec<IVec3> {
        std::iter::once(top)
            .chain(under(networks, content, top))
            .collect()
    };
    let (ours, theirs) = (mast(from), mast(pos));
    let strung: Vec<(IVec3, IVec3)> = (ours.iter())
        .flat_map(|&a| networks.spans(a).iter().map(move |&b| (a, b)))
        .filter(|(_, b)| theirs.contains(b))
        .collect();
    if !strung.is_empty() {
        for (a, b) in strung {
            networks.bypass_change_detection().unstring(a, b);
        }
        return Used::TakenDown;
    }
    match can_string(networks, &Pending::default(), content, voxel, from, pos) {
        Ok(()) => {
            networks.bypass_change_detection().string(from, pos);
            Used::Strung
        }
        // They've gone on to somewhere else, or want a pole between.
        Err(Refused::TooFar { apart, reach }) => {
            *picked = Some(pos);
            Used::PickedInstead { apart, reach }
        }
        Err(why) => {
            // Still picked, to try another.
            *picked = Some(from);
            Used::Refused(why)
        }
    }
}

#[cfg(test)]
mod tests;
