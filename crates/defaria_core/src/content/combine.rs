//! Voxels made of two halves: a double slab, or a stone bottom under a
//! planks top. A state that fills exactly one half of its voxel is a
//! *half* ([`State::half`]); two halves of opposite sides can share a
//! voxel. The chunk keeps the pair beside the voxel (see
//! [`VoxelBlock::Halves`]), and the voxel's own state is one of the
//! engine's [`COMBINED`] block, one per axis: a full opaque block whose
//! two boxes are the halves', so meshing's culling, light, physics and
//! fluid read it as they read any state, while drawing, the crosshair,
//! mining and saves read the pair. Nothing is baked per pair, so any
//! number of halves combine. See "Halves" in `docs/modding.md` and
//! `docs/decisions.md`.

use bevy::prelude::*;

use super::{
    ALL_SIDES, BakedFace, BlockBox, BlockState, Content, Direction, Property, Render, State,
};
use crate::{content::Block, world::VoxelBlock};

/// The id of the engine's block whose states hold two halves: one per
/// axis the halves are split along (its `axis` property). Not defined by
/// any mod.
pub const COMBINED: &str = "combined";

/// Between the names of a voxel's two halves where they're written down
/// together, as a server command takes them:
/// `defaria:stone_slab[half=bottom,…]+defaria:planks_slab[half=top,…]`.
pub const PART_SEPARATOR: char = '+';

/// The sides a voxel's first half can fill: the low side of each axis,
/// in axis order (X, Y, Z). Its second half fills the opposite side.
const LOW_SIDES: [Direction; 3] = [Direction::West, Direction::Down, Direction::North];

/// The half of a voxel on `side`.
pub fn half_box(side: Direction) -> BlockBox {
    let (mut min, mut max) = (Vec3::ZERO, Vec3::ONE);
    let axis = axis(side);
    if side.normal()[axis] < 0 {
        max[axis] = 0.5;
    } else {
        min[axis] = 0.5;
    }
    BlockBox { min, max }
}

/// The index of the axis `side` is on: 0 for X, 1 for Y, 2 for Z.
fn axis(side: Direction) -> usize {
    side.normal()
        .abs()
        .to_array()
        .iter()
        .position(|&c| c != 0)
        .unwrap()
}

/// The side of its voxel `state` fills half of, if it's a half that can
/// share its voxel with another: its only box is that half, it covers that
/// side completely, the crosshair picks it by that box, it's drawn
/// opaque, gives off no light, and it's a plain block (no fluid, block
/// entity, script, connections, support or parts drawn by their
/// neighbours, and not replaceable), whose voxel holds nothing but its
/// state.
fn half_side(state: &State, block: &Block) -> Option<Direction> {
    let plain = state.render == Render::Opaque
        && !state.emits_light()
        && state.fluid.is_none()
        && state.conduit.is_none()
        && state.machine.is_none()
        && block.block_entity.is_none()
        && block.script.is_none()
        && block.connections.is_none()
        && block.support.is_none()
        && state.next_parts.is_empty()
        && !state.replaceable;
    let &[only] = &state.collision[..] else {
        return None;
    };
    // The crosshair picks it by that box too, so it can tell the halves
    // of a voxel apart.
    if state.target != [only] {
        return None;
    }
    Direction::ALL
        .into_iter()
        .find(|&side| only == half_box(side) && state.occludes(side))
        .filter(|_| plain)
}

/// The axis (0 for X, 1 for Y, 2 for Z) a voxel is split along when it
/// holds a half on `low` and one on `high`, in that order: `low` the low
/// side of an axis (west, down or north) and `high` its opposite.
pub fn split_axis(low: Direction, high: Direction) -> Option<usize> {
    (LOW_SIDES.contains(&low) && high == low.opposite()).then(|| axis(low))
}

/// Whether `pos` lies on the plane between the two halves of the axis
/// `side` is on.
fn on_middle(pos: Vec3, side: Direction) -> bool {
    (pos[axis(side)] - 0.5).abs() < 1e-4
}

/// The state of a voxel holding two halves split along `axis`, as part
/// of `block`: a full opaque block, with the two halves' boxes, the low
/// one first. It draws nothing itself; its halves' faces are drawn.
fn combined_state(axis: usize, block: usize) -> State {
    let low = half_box(LOW_SIDES[axis]);
    let high = half_box(LOW_SIDES[axis].opposite());
    State {
        block,
        name: "Two Halves".into(),
        values: vec![("axis".into(), AXES[axis].into())],
        collision: vec![low, high],
        target: vec![low, high],
        target_reaches: vec![None; 2],
        occludes: ALL_SIDES,
        render: Render::Opaque,
        ..default()
    }
}

/// The values of the [`COMBINED`] block's `axis` property, in axis order.
const AXES: [&str; 3] = ["x", "y", "z"];

/// Marks every half ([`State::half`]) and, if there are any, adds the
/// engine's [`COMBINED`] block after every mod's blocks: a state for
/// each axis two halves can be split along. Reports an error if there's
/// no room for its states.
pub(super) fn add_combined(content: &mut Content, errors: &mut Vec<String>) {
    for i in 1..content.states.len() {
        let half = half_side(&content.states[i], &content.blocks[content.states[i].block]);
        content.states[i].half = half;
    }
    if content.states.iter().all(|state| state.half.is_none()) {
        return;
    }
    let first = content.states.len();
    if first + AXES.len() > u16::MAX as usize + 1 {
        errors.push("out of block states: halves (slabs) can't share a voxel".into());
        return;
    }
    let block = content.blocks.len();
    content.blocks.push(Block {
        id: COMBINED.into(),
        properties: vec![Property {
            name: "axis".into(),
            values: AXES.map(String::from).to_vec(),
            materials: false,
            item: false,
            place: None,
        }],
        first_state: first as u16,
        state_count: AXES.len() as u16,
        connections: None,
        corners: None,
        block_entity: None,
        script: None,
        support: None,
        next: Vec::new(),
    });
    content.block_index.insert(COMBINED.into(), block);
    for axis in 0..AXES.len() {
        content.states.push(combined_state(axis, block));
    }
    content.combined = Some(std::array::from_fn(|axis| {
        BlockState((first + axis) as u16)
    }));
}

impl Content {
    /// The side of its voxel `state` fills half of, if it's a half that
    /// can share its voxel with another.
    pub fn half(&self, state: BlockState) -> Option<Direction> {
        self.state(state).half
    }

    /// Whether `state` is one of the [`COMBINED`] block's: a voxel holding
    /// two halves, which its chunk keeps beside it.
    pub fn is_combined(&self, state: BlockState) -> bool {
        self.combined.is_some_and(|states| states.contains(&state))
    }

    /// `a` and `b` in the order a voxel holds them, the one on the low
    /// side (west, down or north) first, if they fill opposite halves of
    /// a voxel.
    pub fn pair(&self, a: BlockState, b: BlockState) -> Option<[BlockState; 2]> {
        let (side_a, side_b) = (self.half(a)?, self.half(b)?);
        if side_a.opposite() != side_b {
            return None;
        }
        Some(if LOW_SIDES.contains(&side_a) {
            [a, b]
        } else {
            [b, a]
        })
    }

    /// The state a voxel holding `halves` has: the [`COMBINED`] block's
    /// for the axis they split it along, if they're a [`Content::pair`]
    /// in that order.
    pub fn combined_state(&self, halves: [BlockState; 2]) -> Option<BlockState> {
        let [low, high] = halves.map(|half| self.half(half));
        Some(self.combined?[split_axis(low?, high?)?])
    }

    /// The [`COMBINED`] block's states, by axis (X, Y, Z), if any mod has
    /// halves.
    pub fn combined_states(&self) -> Option<[BlockState; 3]> {
        self.combined
    }

    /// The state a voxel holding `block` has: its own, or for two halves
    /// the [`COMBINED`] one (see [`Content::combined_state`]). `None` for
    /// two halves that don't fit together.
    pub fn voxel_state(&self, block: VoxelBlock) -> Option<BlockState> {
        match block {
            VoxelBlock::One(state) => Some(state),
            VoxelBlock::Halves(halves) => self.combined_state(halves),
        }
    }

    /// `a` and `b` together in one voxel, if they fill opposite halves of
    /// it.
    pub fn combine(&self, a: BlockState, b: BlockState) -> Option<VoxelBlock> {
        self.pair(a, b).map(VoxelBlock::Halves)
    }

    /// What's left of `block` when its part `part` goes: the other half
    /// of two, or air for anything else.
    pub fn without(&self, block: VoxelBlock, part: BlockState) -> BlockState {
        match block {
            VoxelBlock::Halves([low, high]) if low == part => high,
            VoxelBlock::Halves([low, high]) if high == part => low,
            _ => BlockState::AIR,
        }
    }

    /// The faces of half `state` that show when it shares its voxel with
    /// another, with their numbers among its faces: all but those on the
    /// plane between the two.
    pub fn outer_faces(&self, state: BlockState) -> impl Iterator<Item = (usize, &BakedFace)> {
        let s = self.state(state);
        let side = s.half;
        s.faces.iter().enumerate().filter(move |(_, face)| {
            side.is_none_or(|side| !face.vertices.iter().all(|v| on_middle(v.pos, side)))
        })
    }

    /// What placing `placing` (the state its item places, with the
    /// properties placing picks from the face and view) into a voxel
    /// holding `existing` makes, if `existing` is a half and `placing`'s
    /// block can fill the other half: the two together, and the new half,
    /// the state of `placing`'s block on that side with as many of
    /// `placing`'s values as it can keep (all but its half).
    pub fn fill_half(
        &self,
        existing: VoxelBlock,
        placing: BlockState,
    ) -> Option<(VoxelBlock, BlockState)> {
        let VoxelBlock::One(existing) = existing else {
            return None;
        };
        let side = self.half(existing)?.opposite();
        let half = self.half_like(placing, side)?;
        Some((self.combine(existing, half)?, half))
    }

    /// The state of `state`'s block that fills the half on `side`, with
    /// the same values as `state` for every property placing doesn't pick
    /// (its item's: a slab's rock), and as many of the rest as it can keep.
    fn half_like(&self, state: BlockState, side: Direction) -> Option<BlockState> {
        if self.half(state) == Some(side) {
            return Some(state);
        }
        let block = self.block_of(state);
        let own = &self.state(state).values;
        // How many of `state`'s values `other` keeps, if it keeps every
        // one placing doesn't pick.
        let kept = |other: &State| {
            let mut same = 0;
            let pairs = own.iter().zip(&other.values);
            for (property, (mine, theirs)) in block.properties.iter().zip(pairs) {
                if mine == theirs {
                    same += 1;
                } else if property.place.is_none() {
                    return None;
                }
            }
            Some(same)
        };
        (block.first_state..block.first_state + block.state_count)
            .map(BlockState)
            .filter(|&s| self.state(s).half == Some(side))
            .filter_map(|s| Some((kept(self.state(s))?, s)))
            .max_by_key(|&(same, s)| (same, std::cmp::Reverse(s)))
            .map(|(_, s)| s)
    }

    /// What a voxel holding `block` is called: its state's name, or both
    /// halves'.
    pub fn voxel_name(&self, block: VoxelBlock) -> String {
        match block {
            VoxelBlock::One(state) => self.state(state).name.clone(),
            VoxelBlock::Halves([low, high]) => {
                format!("{} and {}", self.state(low).name, self.state(high).name)
            }
        }
    }
}

#[cfg(test)]
mod tests;
