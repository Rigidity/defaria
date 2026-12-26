//! What each block state does to light: which sides it closes, the
//! light it gives off and how much it dims what comes in. The rules light
//! spreads by, step by step, shared by the server's flood fill
//! (`defaria_server::light`) and the client's dynamic lights, which spread
//! through the voxels the same way (`defaria_client::dynamic_light`).

use bevy::prelude::*;

use super::{Light, MAX_LIGHT, SKY, part_full_dim};
use crate::{
    content::{BlockState, Content, Direction},
    world::Chunk,
};

/// What each block state does to light, looked up once from [`Content`].
#[derive(Resource, Debug, Clone)]
pub struct LightTable {
    /// Per state, a bit per [`DIRECTIONS`] entry: the sides it covers
    /// completely, which light can't pass through in either direction.
    closed: Vec<u8>,
    /// The sky channel is always 0: blocks don't give off sky light.
    emits: Vec<Light>,
    /// Per state, the levels light loses coming into it, on top of the one
    /// per block.
    filter: Vec<u8>,
    /// Per state, how much fluid its voxel has room for (`fluid_room`):
    /// fluid that fills that room is a full voxel of it.
    room: Vec<u16>,
}

impl LightTable {
    pub fn new(content: &Content) -> Self {
        Self {
            closed: content
                .states
                .iter()
                .map(|state| {
                    DIRECTIONS
                        .iter()
                        .enumerate()
                        .filter(|&(_, &d)| {
                            Direction::from_normal(d).is_some_and(|side| state.blocks_light(side))
                        })
                        .fold(0, |bits, (i, _)| bits | 1 << i)
                })
                .collect(),
            emits: content
                .states
                .iter()
                .map(|s| Light::new(0, s.light))
                .collect(),
            filter: content.states.iter().map(|s| s.light_filter).collect(),
            room: content.states.iter().map(|s| s.fluid_room).collect(),
        }
    }

    fn filter(&self, state: BlockState) -> u8 {
        self.filter.get(state.0 as usize).copied().unwrap_or(0)
    }

    fn room(&self, state: BlockState) -> u16 {
        self.room.get(state.0 as usize).copied().unwrap_or(0)
    }

    /// Whether `voxel` holds fluid that doesn't fill the room its block
    /// leaves: what's in the voxel sticks out of it.
    fn part_full(&self, voxel: Lit) -> bool {
        !voxel.fluid.is_air() && voxel.amount < self.room(voxel.block)
    }

    /// The levels part-full fluid in `voxel` takes off the light it passes
    /// on: its fluid's filter, in proportion to how much of its room it
    /// fills, rounded. A film takes off none, a voxel nearly full all of
    /// it, as a full one would; 0 for a full voxel, whose fluid dims the
    /// light coming in instead (see [`LightTable::entering`]). What the
    /// faces lit from the voxel are dimmed by, as they're under it.
    pub fn part_full_dim(&self, voxel: Lit) -> u8 {
        if !self.part_full(voxel) {
            return 0;
        }
        part_full_dim(
            self.filter(voxel.fluid),
            voxel.amount,
            self.room(voxel.block),
        )
    }

    /// Whether light sees a voxel of `block` holding `before` the same as
    /// one holding `after`: the same fluid as far as light goes, and full
    /// in both or part full in both. Only those two changes relight it,
    /// not every unit of fluid that flows.
    pub fn same_fluid_light(
        &self,
        block: BlockState,
        before: Option<(BlockState, u16)>,
        after: Option<(BlockState, u16)>,
    ) -> bool {
        let lit = |fluid: Option<(BlockState, u16)>| {
            let (fluid, amount) = fluid.unwrap_or((BlockState::AIR, 0));
            Lit {
                block,
                fluid,
                amount,
            }
        };
        let (before, after) = (lit(before), lit(after));
        self.same_light(before.fluid, after.fluid)
            && (self.filter(after.fluid) == 0
                || (self.part_full(before), self.part_full_dim(before))
                    == (self.part_full(after), self.part_full_dim(after)))
    }

    /// The sides `state` closes, as [`LightTable::closed`] bits.
    fn closed_bits(&self, state: BlockState) -> u8 {
        self.closed.get(state.0 as usize).copied().unwrap_or(0)
    }

    /// Whether light can't leave `voxel` through its side toward
    /// `DIRECTIONS[direction]` (or come in through it): its block or its
    /// fluid covers it.
    pub fn closed(&self, voxel: Lit, direction: usize) -> bool {
        (self.closed_bits(voxel.block) | self.closed_bits(voxel.fluid)) & 1 << direction != 0
    }

    /// Whether light treats the two states the same: they close the same
    /// sides, give off the same light and dim it as much.
    pub fn same_light(&self, a: BlockState, b: BlockState) -> bool {
        self.closed.get(a.0 as usize) == self.closed.get(b.0 as usize)
            && self.emits.get(a.0 as usize) == self.emits.get(b.0 as usize)
            && self.filter.get(a.0 as usize) == self.filter.get(b.0 as usize)
    }

    /// The level light offered at `level` to `voxel` from outside it gets
    /// in with: less the levels its block and its fluid filter out (water
    /// in with a slab dims light as water alone does). Fluid that doesn't
    /// fill the voxel leaves its light alone, so what sticks out of it is
    /// lit as if it weren't there, and dims the light the voxel passes on
    /// instead, by how full it is (see [`LightTable::spreading`]).
    pub fn entering(&self, voxel: Lit, level: u8) -> u8 {
        let level = level.saturating_sub(self.filter(voxel.block));
        if self.part_full(voxel) {
            level
        } else {
            level.saturating_sub(self.filter(voxel.fluid))
        }
    }

    /// The level `voxel`'s light at `level` spreads with: its own, less
    /// what part-full fluid in it filters out by how full it is. Beyond a
    /// voxel nearly full, light is as it would be if it were full; beyond
    /// a film, as if it weren't there.
    fn spreading(&self, voxel: Lit, level: u8) -> u8 {
        level.saturating_sub(self.part_full_dim(voxel))
    }

    /// The level `channel`'s light at `level` in `voxel` offers its
    /// neighbour toward `DIRECTIONS[direction]`, before that neighbour's
    /// sides and filters: a level less, except full sky light going
    /// straight down.
    pub fn offered(&self, voxel: Lit, level: u8, channel: usize, direction: usize) -> u8 {
        let level = self.spreading(voxel, level);
        if channel == SKY && direction == DOWN && level == MAX_LIGHT {
            MAX_LIGHT
        } else {
            level.saturating_sub(1)
        }
    }

    /// Whether light can't come into `voxel` through all of its sides.
    pub fn closed_all(&self, voxel: Lit) -> bool {
        self.closed_bits(voxel.block) | self.closed_bits(voxel.fluid) == ALL_DIRECTIONS
    }

    /// The level `channel`'s light leaves a voxel of `state` with toward
    /// `DIRECTIONS[direction]`, where it would be `next` through an open
    /// side. Through a covered side only the block's own light gets out (a
    /// light source shines out of every side), so 0 for a block that gives
    /// off none of that colour.
    pub fn leaving(&self, state: Lit, direction: usize, channel: usize, next: u8) -> u8 {
        if self.closed(state, direction) {
            next.min(self.emits(state, channel).saturating_sub(1))
        } else {
            next
        }
    }

    /// The level `channel`'s light reaches a voxel of `to` with, stepping
    /// in from its neighbour of `from` toward `DIRECTIONS[direction]`,
    /// where it would be `next` with nothing in the way: 0 through a side
    /// either covers, and less what `to` filters out.
    pub fn passing(&self, from: Lit, to: Lit, direction: usize, channel: usize, next: u8) -> u8 {
        if self.closed(to, opposite(direction)) {
            0
        } else {
            self.entering(to, self.leaving(from, direction, channel, next))
        }
    }

    /// What `voxel` does to light crossing it that isn't a block's own.
    pub fn crossing(&self, voxel: Lit) -> Crossing {
        Crossing {
            closed: self.closed_bits(voxel.block) | self.closed_bits(voxel.fluid),
            into: u8::MAX - self.entering(voxel, u8::MAX),
            out: self.part_full_dim(voxel),
        }
    }

    /// The `channel` light `voxel` gives off: its block's or its fluid's,
    /// whichever is brighter.
    pub fn emits(&self, voxel: Lit, channel: usize) -> u8 {
        let emits = |state: BlockState| {
            self.emits
                .get(state.0 as usize)
                .map_or(0, |light| light.get(channel))
        };
        emits(voxel.block).max(emits(voxel.fluid))
    }
}

/// What a voxel does to light that isn't a block's own (a light in a
/// player's hand) as it crosses it, worked out once for a spread that
/// looks at the voxel from every side ([`LightTable::crossing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crossing {
    /// The sides light can't pass, as [`LightTable::closed`] bits.
    closed: u8,
    /// The levels its filters take off light coming in.
    into: u8,
    /// The levels part-full fluid in it takes off the light it passes on
    /// ([`LightTable::part_full_dim`]).
    pub out: u8,
}

impl Crossing {
    /// The levels light loses stepping from this voxel into its neighbour
    /// `to`, toward `DIRECTIONS[direction]`, as for block light
    /// ([`LightTable::offered`] and [`LightTable::passing`]): what it
    /// [`loses`](Crossing::loses), or `None` through a side either covers,
    /// which only a block's own light gets out of.
    pub fn step(self, to: Crossing, direction: usize) -> Option<u8> {
        let covered =
            self.closed & 1 << direction != 0 || to.closed & 1 << opposite(direction) != 0;
        (!covered).then(|| self.loses(to))
    }

    /// The levels light loses from the middle of this voxel to the middle of
    /// a neighbour `to`, if the sides between are open: a level a block, and
    /// what part-full fluid in this one and the filters of `to` take off.
    pub fn loses(self, to: Crossing) -> u8 {
        1u8.saturating_add(self.out).saturating_add(to.into)
    }
}

/// What light sees in a voxel: its block and its fluid's block (air for
/// none), and how much fluid. It treats the voxel as both: light stops at
/// a side either covers, it's dimmed by both their filters, and the voxel
/// gives off the brighter light of the two. Fluid that doesn't fill the
/// voxel dims the light the voxel passes on, not its own.
#[derive(Debug, Clone, Copy)]
pub struct Lit {
    pub block: BlockState,
    pub fluid: BlockState,
    pub amount: u16,
}

#[cfg(any(test, feature = "test-support"))]
impl From<BlockState> for Lit {
    /// A voxel of `block` alone, with no fluid.
    fn from(block: BlockState) -> Self {
        Self {
            block,
            fluid: BlockState::AIR,
            amount: 0,
        }
    }
}

impl Lit {
    /// The voxel at `index` in `chunk`.
    pub fn at(chunk: &Chunk, index: usize) -> Self {
        let (fluid, amount) = chunk.fluid_at_index(index);
        Self {
            block: chunk.get_index(index),
            fluid,
            amount,
        }
    }
}

/// [`LightTable::closed`] bits for every side.
const ALL_DIRECTIONS: u8 = (1 << DIRECTIONS.len()) - 1;

/// The index in [`DIRECTIONS`] of the opposite direction.
pub const fn opposite(direction: usize) -> usize {
    direction ^ 1
}

/// The six neighbour directions, each next to its opposite. [`DOWN`]
/// indexes the one below.
pub const DIRECTIONS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];
pub const DOWN: usize = 3;

impl FromWorld for LightTable {
    fn from_world(world: &mut World) -> Self {
        Self::new(world.resource::<Content>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{FULL_FLUID, block, block_with, fixture};

    fn voxel(block: BlockState) -> Lit {
        Lit::from(block)
    }

    /// A step costs what block light loses on it, wherever block light
    /// gets through, and nothing passes where it doesn't.
    #[test]
    fn a_step_costs_what_block_light_loses() {
        let table = LightTable::new(fixture());
        let water = block("water");
        let voxels = [
            voxel(BlockState::AIR),
            voxel(block("stone")),
            voxel(block("glass")),
            voxel(block("leaves")),
            voxel(block_with("slab(stone)", &[("half", "bottom")])),
            voxel(block_with("slab(stone)", &[("half", "top")])),
            voxel(block("vertical_slab(stone)")),
            Lit {
                block: BlockState::AIR,
                fluid: water,
                amount: FULL_FLUID,
            },
            Lit {
                block: BlockState::AIR,
                fluid: water,
                amount: FULL_FLUID / 4,
            },
        ];
        let red = 1;
        for from in voxels {
            for to in voxels {
                for direction in 0..DIRECTIONS.len() {
                    let next = table.offered(from, MAX_LIGHT, red, direction);
                    let block_light = table.passing(from, to, direction, red, next);
                    match table.crossing(from).step(table.crossing(to), direction) {
                        Some(cost) => assert_eq!(
                            MAX_LIGHT.saturating_sub(cost),
                            block_light,
                            "{from:?} to {to:?} toward {direction}"
                        ),
                        None => assert_eq!(block_light, 0, "{from:?} to {to:?}"),
                    }
                }
            }
        }
        // A bottom slab closes its floor: nothing from above gets down
        // through it, but light comes into it from the side.
        let slab = voxel(block_with("slab(stone)", &[("half", "bottom")]));
        let air = voxel(BlockState::AIR);
        let [slab, air] = [slab, air].map(|voxel| table.crossing(voxel));
        assert_eq!(slab.step(air, DOWN), None);
        assert_eq!(air.step(slab, DOWN), Some(1));
        assert_eq!(air.step(slab, 0), Some(1));
    }
}
