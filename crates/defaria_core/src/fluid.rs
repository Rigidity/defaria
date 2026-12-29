//! Fluid in the world, as both sides see it: where its surface is, for
//! swimming and the view from inside it ([`FluidView`]), and an amount of
//! one fluid ([`FluidAmount`]). A fluid is a block with `fluid` set (see
//! `docs/modding.md`), and a voxel holds an amount of one beside its block
//! (see [`Chunk`]). How it flows is the server's (`defaria_server::fluid`,
//! whose module docs say how).
//!
//! With the eyes inside a fluid, the fog is the fluid's color and short,
//! as the fluid's `view` says (see `docs/modding.md`).

use bevy::{ecs::system::SystemParam, prelude::*};

use crate::{
    content::{BlockState, Content, Fluid},
    world::{
        Chunk, ChunkCoord, ChunkMap, ChunkReader, FluidTop, VoxelFluid,
        fluid_fall::{FallCell, FallShape, Falls},
        fluid_surface,
    },
};

/// The smallest `ripple` a fluid can have: a unit flowing between two cells
/// a unit apart would only swap them.
pub const MIN_RIPPLE: u16 = 2;

/// Some amount of one fluid, in [`FULL_FLUID`](crate::content::FULL_FLUID)
/// units (thousandths of a block, as the world counts fluid). The fluid is
/// its block's id, as a machine's [`Tank`](crate::machine::Tank) names it.
/// What anything holding "some of one fluid" (a pipe, a bucket) keeps.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct FluidAmount {
    pub fluid: String,
    pub amount: u64,
}

/// The fluid in the loaded world, to look at: where its surface is, for
/// swimming and the view from inside it, and (on the server) as cells for
/// flow.
///
/// [`FluidView::reader`] reads many voxels near each other faster.
#[derive(SystemParam)]
pub struct FluidView<'w, 's> {
    pub map: Res<'w, ChunkMap>,
    pub chunks: Query<'w, 's, &'static Chunk>,
    pub content: Res<'w, Content>,
}

/// A [`FluidView`] that looks each chunk up once per run of voxels in it.
pub struct FluidReader<'a, 'w, 's> {
    pub chunks: ChunkReader<'a, 'w, 's>,
    pub content: &'a Content,
}

/// The falls of the fluid `kind` in the loaded world.
fn falls<'a>(
    reader: &'a FluidReader<'a, '_, '_>,
    kind: BlockState,
) -> Falls<impl Fn(IVec3) -> FallCell + 'a> {
    let cell = move |pos: IVec3| {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = reader.chunks.chunk(coord);
        chunk.map_or_else(FallCell::default, |chunk| {
            FallCell::of(reader.content, chunk, local)
        })
    };
    Falls { kind, cell }
}

impl<'w, 's> FluidView<'w, 's> {
    /// Reads the chunks a run of voxels at a time (see [`ChunkReader`]),
    /// for reading many voxels near each other.
    pub fn reader(&self) -> FluidReader<'_, 'w, 's> {
        FluidReader {
            chunks: ChunkReader::new(&self.map, &self.chunks),
            content: &self.content,
        }
    }

    /// The block and fluid in the voxel at `pos`, if it's loaded.
    pub fn get_with_fluid(&self, pos: IVec3) -> Option<(BlockState, Option<VoxelFluid>)> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.chunks.get(self.map.get(coord)?).ok()?;
        Some((chunk.at(local), chunk.fluid_at(local)))
    }

    /// The fluid in the voxel at `pos` and how high it's drawn there (see
    /// [`fluid_surface`]), if it's loaded and holds any.
    pub fn voxel(&self, pos: IVec3) -> Option<(BlockState, f32)> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = self.chunks.get(self.map.get(coord)?).ok()?;
        let fluid = chunk.fluid_at(local)?;
        let room = self.content.state(chunk.at(local)).fluid_room;
        Some((fluid.kind, fluid_surface(chunk.fluid_step_at(local), room)))
    }

    /// The fluid in the voxel at `pos`, and the surface it has where it
    /// stands (see [`FluidTop`]): what falls is drawn as [`Self::fall`].
    pub fn surface(&self, pos: IVec3) -> Option<(BlockState, FluidTop)> {
        let (kind, _) = self.voxel(pos)?;
        let reader = self.reader();
        Some((kind, falls(&reader, kind).top(pos)))
    }

    /// The fluid in the voxel at `pos` and where it is in it, if it falls
    /// through it or into it: thinner than the voxel (see
    /// [`fluid_fall`](crate::world::fluid_fall)).
    pub fn fall(&self, pos: IVec3) -> Option<(BlockState, FallShape)> {
        let (kind, _) = self.voxel(pos)?;
        let reader = self.reader();
        Some((kind, falls(&reader, kind).shape(pos)?))
    }

    /// The fluid in the voxel at `pos` and how high it stands above `xz` in
    /// it (each from 0 to 1): 0 beside a fall.
    fn height(&self, pos: IVec3, xz: Vec2) -> Option<(BlockState, f32)> {
        let (kind, _) = self.voxel(pos)?;
        let reader = self.reader();
        let falls = falls(&reader, kind);
        let height = match falls.shape(pos) {
            Some(fall) => fall.height(xz),
            None => falls.top(pos).at(xz),
        };
        Some((kind, height))
    }

    /// The fluid standing in the voxel at `pos` and how high above `xz` in
    /// it, if it stands there (see [`Falls::stands`]).
    fn standing(&self, pos: IVec3, xz: Vec2) -> Option<(BlockState, f32)> {
        let (kind, _) = self.voxel(pos)?;
        let reader = self.reader();
        let falls = falls(&reader, kind);
        falls.stands(pos).then(|| (kind, falls.top(pos).at(xz)))
    }

    /// The fluid `point` is in, below its surface.
    pub fn fluid_at(&self, point: impl Into<bevy::math::DVec3>) -> Option<BlockState> {
        let point = point.into();
        let pos = point.floor().as_ivec3();
        let (kind, height) = self.height(pos, (point.xz() - pos.xz().as_dvec2()).as_vec2())?;
        (point.y < f64::from(pos.y) + f64::from(height)).then_some(kind)
    }

    /// How a fluid flows and feels.
    pub fn fluid(&self, kind: BlockState) -> Option<&Fluid> {
        self.content.state(kind).fluid.as_ref()
    }

    /// How much of the height from `bottom` to `top`, up the column of
    /// voxels at `(x, z)`, is under standing fluid, as a fraction from 0 to
    /// 1, and the fluid most of that is. `None` if none of it is. What falls
    /// past holds nothing up, however thick, so there's no swimming up it.
    pub fn immersion(&self, x: f64, z: f64, bottom: f64, top: f64) -> Option<(BlockState, f64)> {
        let mut depths: Vec<(BlockState, f64)> = Vec::new();
        for y in bottom.floor() as i32..=top.floor() as i32 {
            let pos = IVec3::new(x.floor() as i32, y, z.floor() as i32);
            let xz = Vec2::new((x - x.floor()) as f32, (z - z.floor()) as f32);
            let Some((kind, height)) = self.standing(pos, xz) else {
                continue;
            };
            let under = (y as f64 + height as f64).min(top) - (y as f64).max(bottom);
            if under <= 0.0 {
                continue;
            }
            match depths.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, depth)) => *depth += under,
                None => depths.push((kind, under)),
            }
        }
        let total: f64 = depths.iter().map(|(_, depth)| depth).sum();
        let (kind, _) = depths.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((kind, (total / (top - bottom)).min(1.0)))
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::{
        content::{FULL_FLUID, block, fixture},
        player::SIZE,
        testing::{ChunkMapPlugin, insert_chunk},
    };

    /// You're in a fall only where it's drawn: against the cliff it runs
    /// down, up to its thickness, and not in front of it. However thick, it
    /// can't be swum up: only what it lands in holds a player up.
    #[test]
    fn a_fall_is_only_as_thick_as_it_looks() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ChunkMapPlugin))
            .insert_resource(fixture().clone());
        let mut chunk = Chunk::default();
        let water = |part| VoxelFluid::of(block("water"), FULL_FLUID / part);
        // A thin one at z = 1, one that fills most of its voxel at 5, and one
        // that fills all of it at 9.
        let thick = VoxelFluid::of(block("water"), 800);
        for (z, water) in [(1, water(4)), (5, thick), (9, water(1))] {
            for y in 1..10 {
                chunk.set(3, y as usize, z as usize, block("stone"));
                chunk.set_fluid_at(IVec3::new(4, y, z), water, FULL_FLUID);
            }
            for x in 1..=4 {
                chunk.set_fluid_at(IVec3::new(x, 10, z), water, FULL_FLUID);
            }
        }
        // What they land in.
        for z in [1, 5, 9] {
            chunk.set(4, 0, z, block("stone"));
            chunk.set_fluid_at(IVec3::new(4, 1, z as i32), water(2), FULL_FLUID);
        }
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        app.world_mut()
            .run_system_once(|fluids: FluidView| {
                let water = Some(block("water"));
                assert_eq!(fluids.fluid_at(Vec3::new(4.2, 5.5, 1.5)), water);
                assert_eq!(fluids.fluid_at(Vec3::new(4.3, 5.5, 1.5)), None);
                for z in [1.5, 5.5, 9.5] {
                    for x in [4.1, 4.0 + SIZE.x / 2.0] {
                        assert_eq!(fluids.immersion(x, z, 5.0, 5.0 + SIZE.y), None);
                        let (kind, under) = fluids.immersion(x, z, 1.0, 2.0).unwrap();
                        assert_eq!(Some(kind), water);
                        assert!((under - 0.5).abs() < 0.05, "{under}");
                    }
                }
            })
            .unwrap();
    }
}
