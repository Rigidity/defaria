//! Cables strung through the air between conduits that hold them (a
//! conduit's `spans`): power poles. A cable joins its ends' networks as if
//! they touched ([`SpanEdits`]); nothing collides with it, and only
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

use bevy::{math::DVec3, platform::collections::HashMap, prelude::*};

use super::{NetworkId, Networks, RememberedConduits};
use defaria_core::{
    content::{BlockState, Conduit, Content, Spans},
    line_view::in_the_way,
    world::{Chunk, ChunkMap, ChunkReader, VoxelChanged},
};

/// Poles the land grew with, in chunks that loaded for the first time,
/// for [`string_new_poles`].
#[derive(Resource, Debug, Default)]
pub struct NewPoles(pub Vec<IVec3>);

/// A change to a cable between two conduits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanEdit {
    String(IVec3, IVec3),
    TakeDown(IVec3, IVec3),
}

/// Cables to string and take down when the networks are next updated, in
/// order. Whoever adds one reads what cables there are through it, so
/// several changes made before then go by each other.
#[derive(Resource, Debug, Default)]
pub struct SpanEdits(Vec<SpanEdit>);

impl SpanEdits {
    /// Strings a cable between the conduits at `a` and `b`, if they're there
    /// then and hold cables that join. Whether it's allowed is whoever asks'
    /// to check ([`can_string`]).
    pub fn string(&mut self, a: IVec3, b: IVec3) {
        self.0.push(SpanEdit::String(a, b));
    }

    pub fn take_down(&mut self, a: IVec3, b: IVec3) {
        self.0.push(SpanEdit::TakeDown(a, b));
    }

    /// What's to be done, which it then forgets.
    pub(super) fn take(&mut self) -> Vec<SpanEdit> {
        match self.0.is_empty() {
            true => Vec::new(),
            false => std::mem::take(&mut self.0),
        }
    }

    /// Where the cables of the conduit at `pos` will go once they're done.
    pub fn cables_at(&self, networks: &Networks, pos: IVec3) -> Vec<IVec3> {
        let mut ends = networks.spans(pos).to_vec();
        for &edit in &self.0 {
            let (SpanEdit::String(a, b) | SpanEdit::TakeDown(a, b)) = edit;
            let end = match pos {
                _ if pos == a => b,
                _ if pos == b => a,
                _ => continue,
            };
            ends.retain(|&other| other != end);
            if matches!(edit, SpanEdit::String(..)) {
                ends.push(end);
            }
        }
        ends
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

/// Whether a cable can be strung between the conduits at `a` and `b`, once
/// `edits` are done. What's in a chunk that isn't loaded isn't known
/// to be in the way.
pub fn can_string(
    networks: &Networks,
    edits: &SpanEdits,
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
        if edits.cables_at(networks, pos).len() as u32 >= spans.most {
            return Err(Refused::Full {
                pos,
                most: spans.most,
            });
        }
    }
    match in_the_way(content, &voxel, (a, from), (b, to)) {
        Some(pos) => Err(Refused::InTheWay(
            pos,
            voxel(pos).unwrap_or(BlockState::AIR),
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
    mut broken: MessageReader<VoxelChanged>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&'static Chunk>,
    networks: Res<Networks>,
    mut edits: ResMut<SpanEdits>,
) {
    let blocks = ChunkReader::new(&map, &chunks);
    // The highest pole left of the mast from `pos` down. (The networks still
    // have those that are gone. One that isn't loaded is as it was.)
    let left = |pos: IVec3| {
        let there = |&pos: &IVec3| blocks.get(pos).is_none_or(|state| holds(&content, state));
        std::iter::once(pos)
            .chain(under(&networks, &content, pos))
            .find(there)
    };
    for edit in broken.read() {
        if !holds(&content, edit.before) || holds(&content, edit.after) {
            continue;
        }
        if let Some(to) = left(edit.pos) {
            let voxel = |pos| blocks.get(pos);
            let ends = |end| left(end).into_iter().collect();
            move_cables(&networks, &mut edits, &content, voxel, edit.pos, to, ends);
        }
    }
}

/// Moves the cables of the conduit at `from` to the one at `to`, each with
/// its other end at the first of what `ends` gives for it that it can be
/// strung to. One that can't be stays.
fn move_cables(
    networks: &Networks,
    edits: &mut SpanEdits,
    content: &Content,
    voxel: impl Fn(IVec3) -> Option<BlockState>,
    from: IVec3,
    to: IVec3,
    ends: impl Fn(IVec3) -> Vec<IVec3>,
) {
    for end in edits.cables_at(networks, from) {
        // Taken down first, which makes room at the far end.
        let before = edits.0.len();
        edits.take_down(from, end);
        let next = (ends(end).into_iter())
            .find(|&end| can_string(networks, edits, content, &voxel, to, end).is_ok());
        match next {
            Some(end) => edits.string(to, end),
            None => edits.0.truncate(before),
        }
    }
}

/// Strings poles that were just placed, or grew with the land: one on
/// another takes over its cables, and one that has none is strung to the
/// nearest of each separate line it reaches, the closest of all of them
/// first, so a row that comes at once is strung one to the next.
pub(super) fn string_new_poles(
    mut placed: MessageReader<VoxelChanged>,
    mut grown: ResMut<NewPoles>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&'static Chunk>,
    remembered: Res<RememberedConduits>,
    networks: Res<Networks>,
    mut edits: ResMut<SpanEdits>,
) {
    let mut new: Vec<IVec3> = std::mem::take(&mut grown.bypass_change_detection().0);
    new.extend(
        (placed.read())
            .filter(|edit| holds(&content, edit.after) && !holds(&content, edit.before))
            .map(|edit| edit.pos),
    );
    if new.is_empty() {
        return;
    }
    new.sort_by_key(|pos| (pos.y, pos.x, pos.z));
    new.dedup();
    let blocks = ChunkReader::new(&map, &chunks);
    let voxel = |pos| blocks.get(pos);
    let mut near: Vec<(f64, IVec3, IVec3)> = Vec::new();
    for &pos in &new {
        if !is_top(&networks, &content, pos) {
            continue;
        }
        for under in under(&networks, &content, pos) {
            // To the top of the far mast too, which may have grown as well.
            let ends = |end| vec![content.mast_top(end, |at| networks.state(at)), end];
            move_cables(&networks, &mut edits, &content, voxel, under, pos, ends);
        }
        if !edits.cables_at(&networks, pos).is_empty() {
            continue;
        }
        let Some((_, spans)) = pole(&networks, &content, pos) else {
            continue;
        };
        let here = spans.hangs_at(pos);
        let reach = f64::from(spans.reach);
        near.extend(
            (networks.poles())
                .filter(|&other| other != pos)
                // One that isn't loaded can't be seen to be free.
                .filter(|&other| blocks.get(other).is_some() || remembered.has(other))
                .map(|other| {
                    let there = other.as_dvec3() + DVec3::splat(0.5);
                    (here.distance(there), pos, other)
                })
                .filter(|&(apart, ..)| apart <= reach + 1.0),
        );
    }
    near.sort_by(|a, b| {
        let places = |at: &(f64, IVec3, IVec3)| (at.1.to_array(), at.2.to_array());
        a.0.total_cmp(&b.0).then_with(|| places(a).cmp(&places(b)))
    });
    // Cables are strung on the next update: until then, the lines those
    // found here join count as one.
    let mut joined = Joined::default();
    for (_, pos, other) in near {
        let (Some(own), Some(line)) = (networks.at(pos), networks.at(other)) else {
            continue;
        };
        if joined.find(own) == joined.find(line) || !is_top(&networks, &content, other) {
            continue;
        }
        if can_string(&networks, &edits, &content, voxel, pos, other).is_ok() {
            edits.string(pos, other);
            joined.join(own, line);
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
    networks: &Networks,
    edits: &mut SpanEdits,
    content: &Content,
    voxel: impl Fn(IVec3) -> Option<BlockState>,
    picked: &mut Option<IVec3>,
    pos: IVec3,
) -> Used {
    let top = |pos: IVec3| content.mast_top(pos, |at| networks.state(at));
    let pos = top(pos);
    // One that's gone since isn't picked any more.
    let from = (picked.take())
        .filter(|&from| pole(networks, content, from).is_some())
        .map(top);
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
        .flat_map(|&a| (edits.cables_at(networks, a).into_iter()).map(move |b| (a, b)))
        .filter(|(_, b)| theirs.contains(b))
        .collect();
    if !strung.is_empty() {
        for (a, b) in strung {
            edits.take_down(a, b);
        }
        return Used::TakenDown;
    }
    match can_string(networks, edits, content, voxel, from, pos) {
        Ok(()) => {
            edits.string(from, pos);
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
