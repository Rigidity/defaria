//! Reading and writing voxels by world position, across every loaded
//! chunk.

use bevy::{ecs::system::SystemParam, prelude::*};

use super::{
    CHUNK_SIZE, Chunk, ChunkCache, ChunkCoord, ChunkMap, DamageChanged, FlowRedraws, FluidCause,
    FluidChanged, KeptVoxel, PropertiesUpdated, VoxelBlock, VoxelChanged, VoxelFluid,
};
use crate::{
    content::{BlockState, Content, FULL_FLUID},
    day::WorldTime,
    mending::{Damage, MendClock, PartDamage},
};

/// How many voxels around a chunk its drawing reads on each side: two, as
/// a fluid face's corner averages the flow of the voxels around it (see
/// `meshing::scroll`), which depends on the voxels around those. A voxel's
/// change redraws the chunks this close to it.
pub const MARGIN: i32 = 2;

/// Reads and writes voxels by world position, across every chunk.
#[derive(SystemParam)]
pub struct Voxels<'w, 's> {
    map: Res<'w, ChunkMap>,
    /// The chunk last looked up, so voxels read one after another in a
    /// chunk find it without hashing.
    last: Local<'s, ChunkCache>,
    chunks: Query<'w, 's, &'static mut Chunk>,
    // Only the server simulates leaf decay.
    tree_changes: Option<ResMut<'w, Messages<super::TreeChange>>>,
    retiring: Option<ResMut<'w, super::RetiringEntities>>,
    changes: MessageWriter<'w, VoxelChanged>,
    fluid_changes: MessageWriter<'w, FluidChanged>,
    updates: MessageWriter<'w, PropertiesUpdated>,
    damages: MessageWriter<'w, DamageChanged>,
    content: Res<'w, Content>,
    /// What damaged blocks have mended by.
    time: Res<'w, WorldTime>,
    /// Where there is one (the server), the chunks flow redrew go here
    /// rather than being marked changed at once (see [`FlowRedraws`]).
    flow_redraws: Option<ResMut<'w, FlowRedraws>>,
}

impl Voxels<'_, '_> {
    /// Whether this position still indexes a previous block's parts.
    pub fn retiring(&self, pos: IVec3) -> bool {
        self.retiring.as_ref().is_some_and(|r| r.0.contains(&pos))
    }

    /// The entity of the chunk at `coord`, if it's loaded.
    #[inline]
    fn entity(&self, coord: ChunkCoord) -> Option<Entity> {
        self.map.get_cached(coord, &self.last)
    }

    /// The chunk at `coord`, if it's loaded.
    pub fn chunk(&self, coord: ChunkCoord) -> Option<&Chunk> {
        self.chunks.get(self.entity(coord)?).ok()
    }

    /// Notes that the chunk at `coord` has had `rain`, which changes
    /// nothing drawn.
    pub fn had_rain(&mut self, coord: ChunkCoord, rain: super::RainHad) {
        if let Some(mut chunk) = self.entity(coord).and_then(|e| self.chunks.get_mut(e).ok()) {
            chunk.bypass_change_detection().rain = rain;
        }
    }

    pub fn trees(&self, coord: ChunkCoord) -> Option<&[super::TreePiece]> {
        Some(&self.chunks.get(self.entity(coord)?).ok()?.trees)
    }

    pub fn trees_at(&self, pos: IVec3) -> impl Iterator<Item = &super::Stem> {
        let (coord, local) = ChunkCoord::split(pos);
        self.entity(coord)
            .and_then(|entity| self.chunks.get(entity).ok())
            .into_iter()
            .flat_map(move |chunk| chunk.trees_at(local))
    }

    /// The trees the voxel at `pos` is part of, each with whether it's one
    /// of its logs.
    pub fn tree_parts_at(&self, pos: IVec3) -> impl Iterator<Item = (&super::Stem, bool)> {
        self.entity(ChunkCoord::split(pos).0)
            .and_then(|entity| self.chunks.get(entity).ok())
            .into_iter()
            .flat_map(move |chunk| chunk.tree_parts_at(pos))
    }

    /// Whether the voxel at `pos` is one of `stem`'s logs.
    pub fn is_log_of(&self, stem: &super::Stem, pos: IVec3) -> bool {
        self.tree_parts_at(pos)
            .any(|(owner, log)| log && owner == stem)
    }

    /// The logs `stem` still has in the loaded chunks, from the lowest up,
    /// if it's a shaped tree, and the chunks it may have more in, which
    /// aren't loaded.
    pub fn logs_of(&self, stem: &super::Stem) -> (Vec<IVec3>, Vec<ChunkCoord>) {
        let reach = IVec3::new(stem.reach.into(), 0, stem.reach.into());
        let min = ChunkCoord::split(stem.root - reach).0.0;
        let top = IVec3::Y * (stem.height - 1);
        let max = ChunkCoord::split(stem.root + top + reach).0.0;
        let (mut logs, mut missing) = (Vec::new(), Vec::new());
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let coord = ChunkCoord(IVec3::new(x, y, z));
                    let Some(trees) = self.trees(coord) else {
                        missing.push(coord);
                        continue;
                    };
                    for piece in trees.iter().filter(|piece| piece.stem == *stem) {
                        logs.extend(
                            (piece.logs.iter())
                                .map(|&log| coord.origin() + Chunk::position_of(log as usize)),
                        );
                    }
                }
            }
        }
        logs.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
        (logs, missing)
    }

    /// Records a log grown by a feature: see [`Self::mark_tree`].
    pub fn mark_log(&mut self, pos: IVec3, stem: &super::Stem) {
        self.mark_part(pos, stem, true);
    }

    /// Records a part grown by a feature, never an ordinary placement.
    pub fn mark_tree(&mut self, pos: IVec3, stem: &super::Stem) {
        self.mark_part(pos, stem, false);
    }

    fn mark_part(&mut self, pos: IVec3, stem: &super::Stem, log: bool) {
        let (coord, local) = ChunkCoord::split(pos);
        if let Some(mut chunk) = self.entity(coord).and_then(|e| self.chunks.get_mut(e).ok()) {
            // A new crown can claim an existing leaf without setting
            // its voxel. Cancel any deadline left by the previous cut.
            if let Some(changes) = &mut self.tree_changes
                && !(if stem.is_shaped() {
                    log
                } else {
                    stem.in_trunk(pos)
                })
                && chunk.trees_at(local).next().is_some()
            {
                changes.write(super::TreeChange::LeafSupported(pos));
            }
            let chunk = chunk.bypass_change_detection();
            if log {
                chunk.mark_log(local, stem);
            } else {
                chunk.mark_tree(local, stem);
            }
        }
    }

    /// The block at a world position; `None` outside the world or in a
    /// chunk that isn't loaded.
    pub fn get(&self, pos: IVec3) -> Option<BlockState> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.chunks.get(self.entity(coord)?).ok()?;
        Some(chunk.at(local))
    }

    /// What the voxel at a world position holds that no loaded mod defines
    /// ([`KeptVoxel`]).
    pub fn kept(&self, pos: IVec3) -> Option<&KeptVoxel> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.chunks.get(self.entity(coord)?).ok()?;
        chunk.kept_at(local)
    }

    /// The block at a world position: its state, or the two halves it
    /// holds. `None` outside the loaded chunks.
    pub fn block(&self, pos: IVec3) -> Option<VoxelBlock> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.chunks.get(self.entity(coord)?).ok()?;
        Some(chunk.block_at(local))
    }

    /// What tells how damaged blocks are now.
    fn mend_clock(&self) -> MendClock {
        MendClock::new(&self.content, &self.time)
    }

    /// How damaged the block at a world position is now, having mended
    /// since it was last hit (see `mending`): zeros for one that isn't, or
    /// that isn't loaded.
    pub fn damage(&self, pos: IVec3) -> Damage {
        let (coord, local) = ChunkCoord::split(pos);
        (self.entity(coord))
            .and_then(|entity| self.chunks.get(entity).ok())
            .map_or([0; 2], |chunk| {
                self.mend_clock().damage(chunk.damage_at(local))
            })
    }

    /// Every damaged block in the chunk at `coord`, if it's loaded: where
    /// it is, which of the voxel's [`parts`](VoxelBlock::parts) it is, its
    /// state and how damaged it is.
    pub fn damaged_in(
        &self,
        coord: ChunkCoord,
    ) -> impl Iterator<Item = (IVec3, usize, BlockState, u16)> + '_ {
        let chunk = (self.entity(coord)).and_then(|entity| self.chunks.get(entity).ok());
        let clock = self.mend_clock();
        chunk.into_iter().flat_map(move |chunk| {
            chunk.damaged(clock).flat_map(move |(index, damage)| {
                let local = Chunk::position_of(index);
                let block = chunk.block_at(local);
                let count = block.parts().len();
                (0..count)
                    .map(move |part| {
                        let pos = coord.0 * CHUNK_SIZE as i32 + local;
                        (pos, part, block.parts()[part], damage[part])
                    })
                    .filter(|&(.., damage)| damage > 0)
            })
        })
    }

    /// Sets how damaged the block at a world position is, and returns
    /// whether that changed it. What changed mends from its planet's delay
    /// after now. It isn't an edit and remeshes nothing: it sends
    /// [`DamageChanged`].
    pub fn set_damage(&mut self, pos: IVec3, damage: Damage) -> bool {
        let clock = self.mend_clock();
        self.change_damage(pos, |parts| {
            for (part, share) in parts.iter_mut().zip(damage) {
                if share != clock.left(*part) {
                    *part = damaged(*part, share, clock.after_damage());
                }
            }
        })
    }

    /// A hit leaves this part of the block at a world position as damaged
    /// as `share`, and puts its mending off: the player who hit it can
    /// again in `busy` seconds. One that did nothing but could have
    /// (`share` as it was) puts it off too. Sends [`DamageChanged`].
    pub fn hit(&mut self, pos: IVec3, part: usize, share: u16, busy: f32) {
        let mends_from = self.mend_clock().after_hit(busy);
        self.change_damage(pos, |parts| {
            parts[part] = damaged(parts[part], share, mends_from);
        });
    }

    /// Has `change` change the damage of the block at a world position, and
    /// returns whether it did.
    fn change_damage(&mut self, pos: IVec3, change: impl FnOnce(&mut [PartDamage; 2])) -> bool {
        let clock = self.mend_clock();
        let (coord, local) = ChunkCoord::split(pos);
        let Some(mut chunk) = self
            .entity(coord)
            .and_then(|entity| self.chunks.get_mut(entity).ok())
        else {
            return false;
        };
        let before = chunk.damage_at(local);
        let mut damage = before;
        change(&mut damage);
        if damage == before {
            return false;
        }
        chunk
            .bypass_change_detection()
            .leave_damage_at(local, damage, &clock);
        self.damages.write(DamageChanged { pos });
        true
    }

    /// The block at a world position and the fluid in it; `None` outside
    /// the loaded chunks.
    pub fn get_with_fluid(&self, pos: IVec3) -> Option<(BlockState, Option<VoxelFluid>)> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.chunks.get(self.entity(coord)?).ok()?;
        Some((chunk.at(local), chunk.fluid_at(local)))
    }

    /// How much more of the fluid `kind` the voxel at a world position has
    /// room for: what its block leaves (see `fluid_room`), less the fluid
    /// already there, and none if another fluid is there. `None` outside
    /// the loaded chunks.
    pub fn room_for(&self, pos: IVec3, kind: BlockState) -> Option<u16> {
        let (block, fluid) = self.get_with_fluid(pos)?;
        let room = self.content.state(block).fluid_room;
        Some(match fluid {
            None => room,
            Some(fluid) if fluid.kind == kind => room.saturating_sub(fluid.amount),
            Some(_) => 0,
        })
    }

    /// Sets the block at a world position, and returns whether it's there
    /// to set: there's nothing outside the world or the loaded chunks. A
    /// voxel on a chunk's edge also shows, hides or shades faces of the
    /// chunks across that edge, so they are marked changed too and
    /// remeshed with it. A change sends [`VoxelChanged`].
    ///
    /// The voxel keeps as much of its fluid as the new block leaves room
    /// for (see `fluid_room`): all of it for air, half a block for a slab,
    /// none for stone. What doesn't fit is displaced
    /// ([`VoxelChanged::displaced`]), and flow pushes it aside (see
    /// `fluid`).
    ///
    /// Damage goes with the block that had it: it stays on one that's only
    /// changed state, or on the half that's left of two (see
    /// [`carried_damage`]).
    ///
    /// Setting a voxel to a fluid (a block with `fluid` set) fills it with
    /// that fluid instead: as much as its block leaves room for, or a
    /// whole block in place of a block that leaves none.
    pub fn set(&mut self, pos: IVec3, state: BlockState) -> bool {
        if self.content.state(state).is_fluid() {
            return self.fill(pos, state);
        }
        // Only `set_block` puts two halves in a voxel.
        if self.content.is_combined(state) {
            return false;
        }
        self.put(pos, VoxelBlock::One(state), state, false)
    }

    /// [`Voxels::set`] for a block that may be two halves, which the voxel
    /// then holds (see [`VoxelBlock::Halves`]): its state becomes the
    /// engine's `combined` one for their axis, which leaves no room for
    /// fluid. Two halves that don't fit together aren't put, and it
    /// returns false.
    pub fn set_block(&mut self, pos: IVec3, block: VoxelBlock) -> bool {
        match block {
            VoxelBlock::One(state) => self.set(pos, state),
            VoxelBlock::Halves(halves) => match self.content.combined_state(halves) {
                Some(state) => self.put(pos, block, state, false),
                None => false,
            },
        }
    }

    /// Moves a solid block into or out of a voxel. The caller transfers
    /// its entity and contents at the same time.
    pub fn relocate(&mut self, pos: IVec3, block: VoxelBlock) -> bool {
        let state = match block {
            VoxelBlock::One(state) => state,
            VoxelBlock::Halves(halves) => {
                let Some(state) = self.content.combined_state(halves) else {
                    return false;
                };
                state
            }
        };
        self.put(pos, block, state, true)
    }

    /// Puts `block`, whose voxel's state is `state`, at `pos`.
    fn put(&mut self, pos: IVec3, block: VoxelBlock, state: BlockState, moved: bool) -> bool {
        // (How what's above lies now, to tell whether that changes.)
        let lay_above = self.lies_on_its_own(pos + IVec3::Y);
        let (coord, local) = ChunkCoord::split(pos);
        let Some(mut chunk) = self
            .entity(coord)
            .and_then(|entity| self.chunks.get_mut(entity).ok())
        else {
            return false;
        };
        if chunk.block_at(local) == block {
            return true;
        }
        let before = chunk.at(local);
        if let Some(changes) = &mut self.tree_changes {
            for (stem, _) in chunk.tree_parts_at(pos).filter(|(_, log)| *log) {
                changes.write(super::TreeChange::StemCut(stem.clone()));
            }
        }
        let damage = chunk.damage_at(local);
        if damage != [PartDamage::default(); 2] {
            let carried = carried_damage(&self.content, chunk.block_at(local), damage, block);
            chunk.set_damage_at(local, carried);
        }
        let fluid_before = chunk.fluid_at(local);
        let room = self.content.state(state).fluid_room;
        let fluid_after =
            fluid_before.and_then(|fluid| VoxelFluid::of(fluid.kind, fluid.amount.min(room)));
        match block {
            VoxelBlock::One(state) => chunk.set_at(local, state),
            VoxelBlock::Halves(halves) => chunk.set_halves_at(local, state, halves),
        }
        if fluid_before.is_some() {
            // Drawn afresh, up the new block's room.
            chunk.start_fluid_at(local, fluid_after, room);
        }
        self.touched(pos);
        // What it holds and what lies on it may lie differently now.
        if self.redraw(pos, true, None) {
            self.touched_within(pos, MARGIN);
        }
        self.redraw_above(pos, lay_above, false);
        if !moved
            && let Some(retiring) = &mut self.retiring
            && self.content.block_of(before).has_block_entity()
            && self.content.state(before).block != self.content.state(state).block
        {
            retiring.0.insert(pos);
        }
        self.changes.write(VoxelChanged {
            moved,
            pos,
            before,
            after: state,
            fluid_before,
            fluid_after,
        });
        true
    }

    /// Fills the voxel at a world position with the fluid `kind`, as
    /// [`Voxels::set`] does with a fluid.
    fn fill(&mut self, pos: IVec3, kind: BlockState) -> bool {
        let Some(block) = self.get(pos) else {
            return false;
        };
        let room = match self.content.state(block).fluid_room {
            0 => {
                self.set(pos, BlockState::AIR);
                FULL_FLUID
            }
            room => room,
        };
        self.set_fluid(pos, VoxelFluid::of(kind, room))
    }

    /// Adds up to `amount` of the fluid `kind` to the voxel at a world
    /// position, as much as it has room for (see [`Voxels::room_for`]),
    /// and returns how much it added.
    pub fn pour(&mut self, pos: IVec3, kind: BlockState, amount: u16) -> u16 {
        let added = amount.min(self.room_for(pos, kind).unwrap_or(0));
        if added == 0 {
            return 0;
        }
        let there = self.fluid_amount(pos);
        self.set_fluid(pos, VoxelFluid::of(kind, there + added));
        added
    }

    /// Takes up to `amount` of the fluid in the voxel at a world position,
    /// and returns what it took.
    pub fn drain(&mut self, pos: IVec3, amount: u16) -> Option<VoxelFluid> {
        let (_, fluid) = self.get_with_fluid(pos)?;
        let fluid = fluid?;
        let taken = amount.min(fluid.amount);
        self.set_fluid(pos, VoxelFluid::of(fluid.kind, fluid.amount - taken));
        VoxelFluid::of(fluid.kind, taken)
    }

    /// How much fluid the voxel at a world position holds: 0 for none, or
    /// outside the loaded chunks.
    pub fn fluid_amount(&self, pos: IVec3) -> u16 {
        self.get_with_fluid(pos)
            .and_then(|(_, fluid)| fluid)
            .map_or(0, |fluid| fluid.amount)
    }

    /// Sets the voxel at a world position to `state`, another state of the
    /// block it holds, as the engine does when properties it derives from
    /// the world change. It isn't an edit: it sends [`PropertiesUpdated`]
    /// rather than [`VoxelChanged`], and any fluid it holds is kept, as
    /// much as the new state leaves room for (a stair turned into a corner
    /// has less); what doesn't fit is displaced
    /// ([`PropertiesUpdated::displaced`]), as a block placed in it would
    /// displace it. The chunks that show it are remeshed, once a frame
    /// however many voxels change. Returns whether it changed.
    pub fn update(&mut self, pos: IVec3, state: BlockState) -> bool {
        let (coord, local) = ChunkCoord::split(pos);
        let Some(mut chunk) = self
            .entity(coord)
            .and_then(|entity| self.chunks.get_mut(entity).ok())
        else {
            return false;
        };
        let before = chunk.at(local);
        // Two halves aren't properties: they're put only by `set_block`.
        if before == state || self.content.is_combined(before) || self.content.is_combined(state) {
            return false;
        }
        chunk.bypass_change_detection().update_state(local, state);
        let fluid = chunk.fluid_at(local);
        self.touched(pos);
        // What the new state leaves no room for is displaced.
        let room = self.content.state(state).fluid_room;
        let displaced = fluid.and_then(|fluid| {
            let over = fluid.amount.saturating_sub(room);
            (over > 0).then(|| {
                self.set_fluid(pos, VoxelFluid::of(fluid.kind, room));
                VoxelFluid::of(fluid.kind, over)
            })?
        });
        self.updates.write(PropertiesUpdated {
            pos,
            before,
            after: state,
            displaced,
        });
        true
    }

    /// Sets the fluid in the voxel at a world position, leaving its block
    /// alone, and returns whether it's loaded. It should fit the room the
    /// block leaves (see [`Voxels::room_for`]). The chunks that show it are
    /// remeshed only if it's drawn differently (see
    /// [`Chunk::set_fluid_at`]). Sends [`FluidChanged`] if it changed.
    pub fn set_fluid(&mut self, pos: IVec3, fluid: Option<VoxelFluid>) -> bool {
        self.change_fluid(pos, fluid, FluidCause::Set)
    }

    /// [`Voxels::set_fluid`], for flow moving fluid.
    pub fn flow_fluid(&mut self, pos: IVec3, fluid: Option<VoxelFluid>) -> bool {
        self.change_fluid(pos, fluid, FluidCause::Flowed)
    }

    /// [`Voxels::set_fluid`], for a film thinning as it dries up. The
    /// chunks that show it are redrawn within flow's budget too.
    pub fn dry_fluid(&mut self, pos: IVec3, fluid: Option<VoxelFluid>) -> bool {
        self.change_fluid(pos, fluid, FluidCause::Dried)
    }

    /// [`Voxels::set_fluid`], for what rain leaves on the land, or what of
    /// it dries. The chunks that show it are redrawn within flow's budget
    /// too.
    pub fn rain_fluid(&mut self, pos: IVec3, fluid: Option<VoxelFluid>) -> bool {
        self.change_fluid(pos, fluid, FluidCause::Rained)
    }

    fn change_fluid(&mut self, pos: IVec3, fluid: Option<VoxelFluid>, cause: FluidCause) -> bool {
        let by_flow = cause != FluidCause::Set;
        // (How what's above lies now, to tell whether that changes.)
        let lay_above = self.lies_on_its_own(pos + IVec3::Y);
        let (coord, local) = ChunkCoord::split(pos);
        let Some(mut chunk) = self
            .entity(coord)
            .and_then(|entity| self.chunks.get_mut(entity).ok())
        else {
            return false;
        };
        let before = chunk.fluid_at(local);
        if before == fluid {
            return true;
        }
        debug_assert!(
            fluid
                .is_none_or(|fluid| fluid.amount <= self.content.state(chunk.at(local)).fluid_room),
            "{fluid:?} doesn't fit at {pos}"
        );
        let room = self.content.state(chunk.at(local)).fluid_room;
        let chunk = chunk.bypass_change_detection();
        let drawn_before = chunk.fluid_step_at(local);
        let drawn = chunk.set_fluid_at(local, fluid, room);
        // It may lie on its own fluid, and the fluid above it on it.
        let fresh = before
            .zip(fluid)
            .is_none_or(|(before, after)| before.kind != after.kind);
        let redrawn = self.redraw(pos, fresh, Some(drawn_before));
        if drawn || redrawn {
            // A fluid voxel decides the flow on faces further away than
            // its own neighbours' (see `meshing::scroll`).
            self.redrawn_within(pos, MARGIN, by_flow);
            if by_flow
                && fresh
                && let Some(redraws) = &mut self.flow_redraws
                && [before, fluid]
                    .into_iter()
                    .flatten()
                    .any(|f| self.content.state(f.kind).is_opaque())
            {
                redraws.with_light.insert(coord);
            }
        } else if let Some((a, b)) = before.zip(fluid) {
            // The client follows the same light paths as the server. A
            // filter step can change within one drawn step (e.g. water
            // from 249 to 250). Send the new amount even in that case.
            let filter = self.content.state(a.kind).light_filter;
            let dim = |amount| crate::light::part_full_dim(filter, amount, room);
            if filter != 0
                && ((a.amount == room) != (b.amount == room) || dim(a.amount) != dim(b.amount))
            {
                self.redrawn_within(pos, 0, by_flow);
                if by_flow && let Some(redraws) = &mut self.flow_redraws {
                    redraws.with_light.insert(coord);
                }
            }
        }
        self.redraw_above(pos, lay_above, by_flow);
        self.fluid_changes.write(FluidChanged {
            pos,
            cause,
            before,
            after: fluid,
        });
        true
    }

    /// Draws the fluid at `pos` again as it lies, with no height drawn
    /// before to stick to, as a chunk just loaded needs where it meets the
    /// chunks around it (within a chunk, [`Chunk::redraw_fluid_lying_on_itself`]
    /// does it). The chunks that show it are remeshed if it's drawn
    /// differently, which it returns.
    pub fn redraw_loaded(&mut self, pos: IVec3) -> bool {
        let redrawn = self.redraw(pos, true, None);
        if redrawn {
            self.touched_within(pos, MARGIN);
        }
        redrawn
    }

    /// Draws the fluid above `pos` again, once `pos` has changed, as it now
    /// lies: afresh if it lay on its own fluid before (`lay`) and no longer
    /// does, or the other way round, since the height it was drawn at then
    /// says nothing about how it lies now.
    fn redraw_above(&mut self, pos: IVec3, lay: bool, by_flow: bool) {
        let above = pos + IVec3::Y;
        let fresh = self.lies_on_its_own(above) != lay;
        if self.redraw(above, fresh, None) {
            self.redrawn_within(above, MARGIN, by_flow);
        }
    }

    /// Marks the chunks within `reach` of `pos` changed, as
    /// [`Voxels::touched_within`] does; or if flow redrew `pos` and there
    /// are [`FlowRedraws`], notes them there instead, for the server to
    /// mark within its budget.
    fn redrawn_within(&mut self, pos: IVec3, reach: i32, by_flow: bool) {
        match &mut self.flow_redraws {
            Some(redraws) if by_flow => redraws.chunks.extend(ChunkCoord::within(pos, reach)),
            _ => self.touched_within(pos, reach),
        }
    }

    /// Draws the fluid at `pos` again, as it lies (see
    /// [`Chunk::redraw_fluid_at`]): on a full voxel of itself, or not.
    /// Returns whether it's drawn differently.
    fn redraw(&mut self, pos: IVec3, fresh: bool, drawn: Option<u16>) -> bool {
        let on_its_own = self.lies_on_its_own(pos);
        let (coord, local) = ChunkCoord::split(pos);
        let Some(mut chunk) = self
            .entity(coord)
            .and_then(|entity| self.chunks.get_mut(entity).ok())
        else {
            return false;
        };
        let room = self.content.state(chunk.at(local)).fluid_room;
        chunk
            .bypass_change_detection()
            .redraw_fluid_at(local, room, on_its_own, fresh, drawn)
    }

    /// Whether the fluid at `pos` lies on a full voxel of itself, each in a
    /// voxel with a whole block's room.
    fn lies_on_its_own(&self, pos: IVec3) -> bool {
        let whole = |block: BlockState| self.content.state(block).fluid_room == FULL_FLUID;
        match (
            self.get_with_fluid(pos),
            self.get_with_fluid(pos - IVec3::Y),
        ) {
            (Some((block, Some(here))), Some((below_block, Some(below)))) => {
                here.kind == below.kind
                    && below.amount == FULL_FLUID
                    && whole(block)
                    && whole(below_block)
            }
            _ => false,
        }
    }

    /// Marks the chunks that show the voxel at `pos` changed, so they're
    /// remeshed: a voxel on a chunk's edge also shows, hides or shades
    /// faces of the chunks across that edge.
    fn touched(&mut self, pos: IVec3) {
        self.touched_within(pos, 1);
    }

    /// [`Voxels::touched`], for a voxel whose change reaches `reach`
    /// voxels into the chunks around it.
    fn touched_within(&mut self, pos: IVec3, reach: i32) {
        for touching in ChunkCoord::within(pos, reach) {
            if let Some(mut chunk) = self
                .entity(touching)
                .and_then(|entity| self.chunks.get_mut(entity).ok())
            {
                chunk.set_changed();
            }
        }
    }
}

/// `part` damaged as much as `share`, mending from `mends_from`, or later if
/// something has put that off for longer (another player's slower tool).
fn damaged(part: PartDamage, share: u16, mends_from: u64) -> PartDamage {
    PartDamage::new(share, mends_from.max(part.mends_from))
}

/// The damage `after` has in place of `before`, which had `damage`: each
/// part's own, for one that's still there. That's the same block of the
/// same material, on the same side if it's a half, whatever else its state
/// says.
fn carried_damage(
    content: &Content,
    before: VoxelBlock,
    damage: [PartDamage; 2],
    after: VoxelBlock,
) -> [PartDamage; 2] {
    let same = |a: BlockState, b: BlockState| {
        let (a, b) = (content.state(a), content.state(b));
        a.block == b.block && a.half == b.half && a.material == b.material
    };
    let mut carried = [PartDamage::default(); 2];
    for (part, &state) in after.parts().iter().enumerate() {
        carried[part] = (before.parts().iter().zip(damage))
            .find(|&(&was, _)| same(was, state))
            .map_or_else(PartDamage::default, |(_, damage)| damage);
    }
    carried
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::{
        content::{FULL_FLUID, block, fixture, slab},
        testing::{ChunkMapPlugin, insert_chunk},
    };

    /// The bare systems [`Voxels`] needs, and one chunk with `chunk` in it
    /// at the origin.
    fn voxels_app(chunk: Chunk) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ChunkMapPlugin))
            .insert_resource(fixture().clone());
        let entity = insert_chunk(&mut app, IVec3::ZERO, chunk);
        (app, entity)
    }

    /// Runs `act` on the voxels at `ticks` of the world's time.
    fn at_time<T: Send + Sync + 'static>(
        app: &mut App,
        ticks: u64,
        mut act: impl FnMut(&mut Voxels) -> T + Send + Sync + 'static,
    ) -> T {
        app.world_mut().resource_mut::<WorldTime>().ticks = ticks;
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| act(&mut voxels))
            .unwrap()
    }

    /// Each half mends from its own last hit, and two players' hits put it
    /// off for the longer of the two.
    #[test]
    fn halves_mend_apart_and_hits_put_it_off() {
        let content = fixture();
        let half = |half| {
            let id = "fixture:slab(fixture:stone)";
            content.block_state(id, &[("half", half)]).unwrap()
        };
        let both = content.combine(half("bottom"), half("top")).unwrap();
        let (mut app, _) = voxels_app(Chunk::default());
        let pos = IVec3::new(4, 4, 4);
        let read = |app: &mut App, ticks| at_time(app, ticks, move |voxels| voxels.damage(pos));
        at_time(&mut app, 0, move |voxels| {
            voxels.set_block(pos, both);
            voxels.hit(pos, 0, 30_000, 0.0);
            voxels.hit(pos, 1, 30_000, 0.0);
        });
        // Ten seconds' delay; the top's hit again half way through it.
        at_time(&mut app, 100, move |voxels| voxels.hit(pos, 1, 40_000, 0.0));
        assert_eq!(read(&mut app, 200), [30_000, 40_000]);
        let [low, high] = read(&mut app, 300);
        assert!(low < 30_000);
        assert_eq!(high, 40_000);
        // Hitting the one that's mending leaves the other's time alone.
        at_time(&mut app, 300, move |voxels| {
            voxels.hit(pos, 0, low + 5, 0.0)
        });
        let [now, high] = read(&mut app, 400);
        assert_eq!(now, low + 5);
        assert!(high < 40_000);
        // A quick tool's hit after one that takes a minute.
        at_time(&mut app, 400, move |voxels| {
            voxels.hit(pos, 0, 50_000, 60.0)
        });
        at_time(&mut app, 401, move |voxels| voxels.hit(pos, 0, 60_000, 0.1));
        assert_eq!(read(&mut app, 400 + 1200 + 200)[0], 60_000);
        assert!(read(&mut app, 400 + 1200 + 220)[0] < 60_000);
        assert_eq!(read(&mut app, 10_000), [0; 2]);
        // Setting one's damage leaves the other's time alone too.
        at_time(&mut app, 10_000, move |voxels| {
            voxels.set_damage(pos, [30_000; 2])
        });
        at_time(&mut app, 10_100, move |voxels| {
            voxels.set_damage(pos, [40_000, 30_000])
        });
        let [low, high] = read(&mut app, 10_250);
        assert_eq!(low, 40_000);
        assert!(high < 30_000);
    }

    /// A block whose properties change goes on mending as it was, and one
    /// put in its place starts whole.
    #[test]
    fn mending_goes_with_the_block() {
        let log = |axis: &str| {
            fixture()
                .block_state("fixture:log", &[("axis", axis)])
                .unwrap()
        };
        let (mut app, _) = voxels_app(Chunk::default());
        let pos = IVec3::new(4, 4, 4);
        let read = |app: &mut App, ticks| at_time(app, ticks, move |voxels| voxels.damage(pos)[0]);
        at_time(&mut app, 0, move |voxels| {
            voxels.set(pos, log("y"));
            voxels.set_damage(pos, [60_000, 0]);
        });
        let before = read(&mut app, 500);
        assert!(before < 60_000);
        at_time(&mut app, 500, move |voxels| voxels.set(pos, log("x")));
        assert_eq!(read(&mut app, 500), before);
        assert!(read(&mut app, 501) < before);
        at_time(&mut app, 501, move |voxels| {
            voxels.set(pos, block("stone"));
            voxels.set(pos, log("x"));
        });
        assert_eq!(read(&mut app, 501), 0);
    }

    /// However many blocks of a chunk are damaged, each keeps its own, a
    /// half's alone too.
    #[test]
    fn damage_that_hasnt_mended_is_kept() {
        let (mut app, _) = voxels_app(Chunk::filled(block("stone")));
        let hits = (0..200).map(|n| (Chunk::position_of(n), n % 2));
        for (pos, part) in hits.clone() {
            at_time(&mut app, 0, move |voxels| voxels.hit(pos, part, 9, 0.0));
        }
        for (pos, part) in hits {
            let mut damage = [0; 2];
            damage[part] = 9;
            let kept = at_time(&mut app, 100, move |voxels| voxels.damage(pos));
            assert_eq!(kept, damage, "{pos}");
        }
    }

    /// Damage that's gone isn't kept for ever, however many blocks are hit.
    #[test]
    fn mended_damage_is_forgotten() {
        let (mut app, entity) = voxels_app(Chunk::filled(block("stone")));
        for n in 0..CHUNK_SIZE.pow(3) as u64 {
            let pos = Chunk::position_of(n as usize);
            // Each whole before the next is hit.
            at_time(&mut app, n * 5000, move |voxels| voxels.hit(pos, 0, 9, 0.0));
        }
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        let kept = (0..CHUNK_SIZE.pow(3))
            .filter(|&n| chunk.damage_at(Chunk::position_of(n))[0].share > 0)
            .count();
        assert!((1..16).contains(&kept), "{kept}");
    }

    /// Changing a property of a block of a material no loaded mod defines
    /// (which shows in its default one) keeps its name; replacing it
    /// doesn't.
    #[test]
    fn a_property_changing_keeps_what_no_mod_defines() {
        let (pos, content) = (IVec3::new(4, 4, 4), fixture());
        let log = |axis: &str| {
            content
                .block_state("fixture:log", &[("axis", axis)])
                .unwrap()
        };
        let missing = KeptVoxel {
            block: vec!["fixture:log[axis=y,wood=gone:ebony]".into()],
            ..default()
        };
        let mut chunk = Chunk::default();
        chunk.set_at(pos, log("y"));
        chunk.keep_at(pos, missing.clone());
        let (mut app, _) = voxels_app(chunk);
        let (turned, stone) = (log("x"), block("stone"));
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.update(pos, turned));
                assert_eq!(voxels.get(pos), Some(turned));
                assert_eq!(voxels.kept(pos), Some(&missing));
                voxels.set(pos, stone);
                assert_eq!(voxels.kept(pos), None);
            })
            .unwrap();
    }

    /// Where there are [`FlowRedraws`], fluid flow draws differently notes
    /// its chunks there rather than marking them changed; fluid set by
    /// anything else marks them at once, as does flow without them.
    #[test]
    fn flow_notes_the_chunks_it_redraws_where_theres_a_budget() {
        let water = block("water");
        for budget in [true, false] {
            let (mut app, entity) = voxels_app(Chunk::default());
            if budget {
                app.init_resource::<FlowRedraws>();
            }
            app.update();
            app.world_mut().clear_trackers();
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    voxels.flow_fluid(IVec3::new(4, 4, 4), VoxelFluid::of(water, FULL_FLUID))
                })
                .unwrap();
            let changed = app
                .world_mut()
                .query_filtered::<Entity, Changed<Chunk>>()
                .iter(app.world())
                .any(|e| e == entity);
            let noted = app
                .world()
                .get_resource::<FlowRedraws>()
                .is_some_and(|redraws| redraws.chunks.contains(&ChunkCoord(IVec3::ZERO)));
            assert_eq!((changed, noted), (!budget, budget), "budget: {budget}");
            if budget {
                app.world_mut().clear_trackers();
                app.world_mut()
                    .run_system_once(move |mut voxels: Voxels| {
                        voxels.set_fluid(IVec3::new(6, 4, 4), VoxelFluid::of(water, FULL_FLUID))
                    })
                    .unwrap();
                let changed = app
                    .world_mut()
                    .query_filtered::<Entity, Changed<Chunk>>()
                    .iter(app.world())
                    .any(|e| e == entity);
                assert!(changed, "set by something else: at once");
            }
        }
    }

    /// Setting fluid draws it as it lies: a sliver on a full voxel of its
    /// own fluid at no height, across a chunk's bottom too, and back a
    /// step up once what it lay on is no longer full.
    #[test]
    fn fluid_is_drawn_as_it_lies_on_what_is_below() {
        let (mut app, _) = voxels_app(Chunk::default());
        insert_chunk(&mut app, IVec3::NEG_Y, Chunk::default());
        let water = block("water");
        let step_at = |app: &mut App, pos: IVec3| {
            app.world_mut()
                .run_system_once(move |chunks: Query<(&ChunkCoord, &Chunk)>| {
                    let (coord, local) = ChunkCoord::split(pos);
                    let (_, chunk) = chunks.iter().find(|(c, _)| **c == coord).unwrap();
                    chunk.fluid_step_at(local)
                })
                .unwrap()
        };
        let set = |app: &mut App, pos: IVec3, amount: u16| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    voxels.set_fluid(pos, VoxelFluid::of(water, amount))
                })
                .unwrap();
        };
        // Within the chunk, and over its bottom face.
        for below in [IVec3::new(4, 4, 4), IVec3::new(4, -1, 4)] {
            let sliver = below + IVec3::Y;
            set(&mut app, below, FULL_FLUID);
            set(&mut app, sliver, 4);
            assert_eq!(step_at(&mut app, sliver), 0, "on water at {below}");
            // What it lies on drains a little: the sliver shows again.
            set(&mut app, below, 900);
            assert_eq!(step_at(&mut app, sliver), 1, "on 900 at {below}");
            set(&mut app, below, FULL_FLUID);
            assert_eq!(step_at(&mut app, sliver), 0, "full again at {below}");
        }
    }

    /// A sliver that has just arrived on a pond is drawn at its nearest
    /// height (none for 30 units, under half a step), not held at the
    /// step it was first drawn at; and setting a block under a sliver, or
    /// in its voxel, draws it again as it now lies.
    #[test]
    fn blocks_set_around_a_sliver_draw_it_again() {
        let (mut app, _) = voxels_app(Chunk::default());
        let water = block("water");
        let (below, sliver) = (IVec3::new(4, 4, 4), IVec3::new(4, 5, 4));
        let step_at = |app: &mut App, pos: IVec3| {
            app.world_mut()
                .run_system_once(move |chunks: Query<&Chunk>| {
                    chunks.single().unwrap().fluid_step_at(pos)
                })
                .unwrap()
        };
        let run = |app: &mut App, edit: Box<dyn Fn(&mut Voxels) + Send + Sync>| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| edit(&mut voxels))
                .unwrap();
        };
        run(
            &mut app,
            Box::new(move |v| {
                v.set_fluid(below, VoxelFluid::of(water, FULL_FLUID));
            }),
        );
        run(
            &mut app,
            Box::new(move |v| {
                v.set_fluid(sliver, VoxelFluid::of(water, 30));
            }),
        );
        assert_eq!(step_at(&mut app, sliver), 0, "fresh, at its nearest");
        run(
            &mut app,
            Box::new(move |v| {
                v.set(below, block("stone"));
            }),
        );
        assert_eq!(step_at(&mut app, sliver), 1, "on stone, it shows");
        run(
            &mut app,
            Box::new(move |v| {
                v.set(below, water);
            }),
        );
        assert_eq!(step_at(&mut app, sliver), 0, "on water again");
        // Shown on stone, then a plant set in its voxel, which leaves it a
        // whole block's room: drawn again, at no height.
        run(
            &mut app,
            Box::new(move |v| {
                v.set(below, block("stone"));
            }),
        );
        run(
            &mut app,
            Box::new(move |v| {
                v.set(below, water);
            }),
        );
        run(
            &mut app,
            Box::new(move |v| {
                v.set(sliver, block("daisy"));
            }),
        );
        assert_eq!(step_at(&mut app, sliver), 0, "under a plant");
        run(
            &mut app,
            Box::new(move |v| {
                v.set(sliver, slab("slab(planks)", "bottom"));
            }),
        );
        assert!(step_at(&mut app, sliver) > 0, "in a slab's room, it shows");
    }

    /// A sliver on a pond holds the height it's drawn at while its amount
    /// changes within six tenths of a step of it: 30 units, drawn at no
    /// height, then 34 (over half a step, under six tenths) still at none.
    #[test]
    fn a_sliver_set_again_holds_its_height() {
        let (mut app, _) = voxels_app(Chunk::default());
        let water = block("water");
        let (below, sliver) = (IVec3::new(4, 4, 4), IVec3::new(4, 5, 4));
        let set = |app: &mut App, pos: IVec3, amount: u16| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    voxels.set_fluid(pos, VoxelFluid::of(water, amount))
                })
                .unwrap();
        };
        let step_at = |app: &mut App| {
            app.world_mut()
                .run_system_once(move |chunks: Query<&Chunk>| {
                    chunks.single().unwrap().fluid_step_at(sliver)
                })
                .unwrap()
        };
        set(&mut app, below, FULL_FLUID);
        set(&mut app, sliver, 30);
        assert_eq!(step_at(&mut app), 0);
        set(&mut app, sliver, 34);
        assert_eq!(step_at(&mut app), 0, "held");
        set(&mut app, sliver, 40);
        assert_eq!(step_at(&mut app), 1, "past six tenths");
    }

    /// A sliver drawn again because what it lies on changed remeshes the
    /// chunks that show it: here the chunk above, two voxels away, which
    /// the change below doesn't reach.
    #[test]
    fn a_sliver_drawn_again_remeshes_what_shows_it() {
        let (mut app, _) = voxels_app(Chunk::default());
        insert_chunk(&mut app, IVec3::Y, Chunk::default());
        let water = block("water");
        let (below, sliver) = (IVec3::new(4, 13, 4), IVec3::new(4, 14, 4));
        let changed = app.world_mut().register_system(
            |chunks: Query<(&ChunkCoord, Ref<Chunk>)>| -> Vec<IVec3> {
                let mut changed: Vec<IVec3> = chunks
                    .iter()
                    .filter(|(_, chunk)| chunk.is_changed())
                    .map(|(coord, _)| coord.0)
                    .collect();
                changed.sort_by_key(|c| c.y);
                changed
            },
        );
        let set = |app: &mut App, pos: IVec3, amount: u16| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    voxels.set_fluid(pos, VoxelFluid::of(water, amount))
                })
                .unwrap();
            app.world_mut().run_system(changed).unwrap()
        };
        set(&mut app, below, FULL_FLUID);
        set(&mut app, sliver, 30);
        assert_eq!(set(&mut app, below, 900), [IVec3::ZERO, IVec3::Y]);
    }

    /// A new drawn height redraws the neighbours too. A filter change
    /// alone sends just the fluid's chunk.
    #[test]
    fn fluid_changes_remesh_only_for_a_new_height_or_filter() {
        let edge = IVec3::new(15, 5, 5);
        let mut chunk = Chunk::default();
        chunk.fill_fluid_at(edge, block("water"));
        let (mut app, _) = voxels_app(chunk);
        insert_chunk(&mut app, IVec3::X, Chunk::default());
        let changed = app.world_mut().register_system(
            |chunks: Query<(&ChunkCoord, Ref<Chunk>)>| -> Vec<IVec3> {
                let mut changed: Vec<IVec3> = chunks
                    .iter()
                    .filter(|(_, chunk)| chunk.is_changed())
                    .map(|(coord, _)| coord.0)
                    .collect();
                changed.sort_by_key(|c| c.x);
                changed
            },
        );
        let set_fluid = |app: &mut App, amount: u16| {
            let fluid = VoxelFluid::of(block("water"), amount);
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| voxels.set_fluid(edge, fluid))
                .unwrap();
            app.world_mut().run_system(changed).unwrap()
        };
        set_fluid(&mut app, FULL_FLUID);
        // 500 and 490 are both drawn half a block high.
        assert_eq!(set_fluid(&mut app, 500), [IVec3::ZERO, IVec3::X]);
        assert_eq!(set_fluid(&mut app, 490), Vec::<IVec3>::new());
        assert_eq!(set_fluid(&mut app, 400), [IVec3::ZERO, IVec3::X]);
        assert_eq!(set_fluid(&mut app, 249), [IVec3::ZERO, IVec3::X]);
        assert_eq!(set_fluid(&mut app, 250), [IVec3::ZERO]);
        assert!(set_fluid(&mut app, 251).is_empty());
    }

    /// A voxel keeps as much of its fluid as each block set in it leaves
    /// room for: all for air, half for a slab, none for stone, and says
    /// how much was displaced. Setting it to a fluid fills its room, or
    /// clears a block that leaves none.
    #[test]
    fn blocks_keep_the_fluid_they_leave_room_for() {
        let pos = IVec3::new(3, 4, 5);
        let mut chunk = Chunk::default();
        chunk.set_fluid_at(pos, VoxelFluid::of(block("water"), 250), FULL_FLUID);
        let (mut app, entity) = voxels_app(chunk);
        let set = |app: &mut App, state: BlockState| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| voxels.set(pos, state))
                .unwrap();
            let changes: Vec<VoxelChanged> = app
                .world_mut()
                .resource_mut::<Messages<VoxelChanged>>()
                .drain()
                .collect();
            let fluid_changes: Vec<FluidChanged> = app
                .world_mut()
                .resource_mut::<Messages<FluidChanged>>()
                .drain()
                .collect();
            let chunk = app.world().get::<Chunk>(entity).unwrap();
            (
                chunk.at(pos),
                chunk.fluid_amount_at(pos),
                changes,
                fluid_changes,
            )
        };
        let water = |amount| VoxelFluid::of(block("water"), amount);

        // Filling the water is a change of fluid, not of block.
        let (air, amount, changes, fluid) = set(&mut app, block("water"));
        assert_eq!(
            (air, amount, changes.len()),
            (BlockState::AIR, FULL_FLUID, 0)
        );
        assert_eq!((fluid[0].before, fluid[0].after), (water(250), water(1000)));

        let (slab, amount, changes, _) = set(&mut app, block("slab(stone)"));
        assert_eq!((slab, amount), (block("slab(stone)"), 500));
        assert_eq!(changes[0].displaced(), water(500));

        // Filling a slab fills its half.
        let (_, amount, _, _) = set(&mut app, block("water"));
        assert_eq!(amount, 500);

        let (stone, amount, changes, _) = set(&mut app, block("stone"));
        assert_eq!((stone, amount), (block("stone"), 0));
        assert_eq!(changes[0].displaced(), water(500));

        // Water poured where stone is takes its place.
        let (air, amount, changes, _) = set(&mut app, block("water"));
        assert_eq!(
            (air, amount, changes.len()),
            (BlockState::AIR, FULL_FLUID, 1)
        );
        assert_eq!(changes[0].displaced(), None);
        // A plant takes up no room: it keeps all of the water.
        let (_, amount, changes, _) = set(&mut app, block("tuft"));
        assert_eq!(amount, FULL_FLUID);
        assert_eq!(changes[0].displaced(), None);
        let (_, amount, changes, _) = set(&mut app, BlockState::AIR);
        assert_eq!(
            (amount, changes[0].displaced()),
            (FULL_FLUID, None),
            "breaking keeps it"
        );
    }

    /// Two halves go in a voxel together: its state is the engine's for
    /// their axis, which leaves no room for its fluid, and it changes when
    /// either half does. Setting a state there takes them both out; two
    /// halves that don't fit, or the engine's state alone, aren't put.
    #[test]
    fn two_halves_share_a_voxel() {
        let pos = IVec3::new(3, 4, 5);
        let mut chunk = Chunk::default();
        chunk.set_at(pos, slab("slab(stone)", "bottom"));
        chunk.start_fluid_at(pos, VoxelFluid::of(block("water"), 500), FULL_FLUID / 2);
        let (mut app, entity) = voxels_app(chunk);
        let mut put = |block: VoxelBlock| {
            let done = app
                .world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    (voxels.set_block(pos, block), voxels.block(pos))
                })
                .unwrap();
            let changes: Vec<VoxelChanged> = app
                .world_mut()
                .resource_mut::<Messages<VoxelChanged>>()
                .drain()
                .collect();
            let chunk = app.world().get::<Chunk>(entity).unwrap();
            (
                done,
                chunk.at(pos),
                chunk.fluid_amount_at(pos),
                changes.len(),
            )
        };
        let content = fixture();
        let (bottom, top) = (slab("slab(stone)", "bottom"), slab("slab(planks)", "top"));
        let both = content.combine(bottom, top).unwrap();
        let combined = content.voxel_state(both).unwrap();
        let ((done, read), state, fluid, changes) = put(both);
        assert!(done);
        assert_eq!(read, Some(both));
        assert_eq!((state, fluid, changes), (combined, 0, 1));
        // Another top, the same state: still a change.
        let other = content
            .combine(bottom, slab("slab(thatch)", "top"))
            .unwrap();
        let ((_, read), state, _, changes) = put(other);
        assert_eq!((read, state, changes), (Some(other), combined, 1));
        // The same again: none.
        assert_eq!(put(other).3, 0);
        // A state takes both halves out.
        let ((_, read), state, _, _) = put(VoxelBlock::One(top));
        assert_eq!((read, state), (Some(VoxelBlock::One(top)), top));
        // Halves that don't fit, and the engine's state, aren't put.
        let ((done, read), _, _, changes) = put(VoxelBlock::Halves([top, bottom]));
        assert_eq!(
            (done, read, changes),
            (false, Some(VoxelBlock::One(top)), 0)
        );
        let ((done, read), _, _, _) = put(VoxelBlock::One(combined));
        assert_eq!((done, read), (false, Some(VoxelBlock::One(top))));
        // Nor does updating a voxel's properties make it the engine's state
        // or change a voxel of two halves (a script setting `axis`).
        put(both);
        let updated = app
            .world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                let other_axis = fixture().combined_states().unwrap()[0];
                voxels.update(pos, other_axis)
            })
            .unwrap();
        assert!(!updated);
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert_eq!(chunk.block_at(pos), both);
    }
}
