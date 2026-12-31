//! Building a chunk's meshes, one custom mesh per render (opaque, cut-out
//! and translucent). `light` lights the chunks, and `voxel_material`
//! draws the meshes.
//!
//! Meshing copies each block state's baked model faces into the chunk mesh,
//! leaving out the faces covered by the neighbour on their `cull` side,
//! including across chunk borders, and the faces of its parts drawn by
//! their neighbours (a part's `next`) where the blocks around match. It reads a [`Neighborhood`]: a copy of the
//! chunk's blocks and light plus the one-voxel layer around it from the
//! neighbouring chunks, so meshing never looks anything up in other chunks.
//! Greedy meshing is the next step if vertex counts become a problem.
//!
//! # Lighting in the mesh
//!
//! Each corner of a face gets an ambient occlusion level and a light level
//! per channel, Minecraft's "smooth lighting":
//!
//! - **Ambient occlusion** looks at the three voxels touching the corner in
//!   the layer in front of the face: the two along its edges and the one
//!   diagonally across. Each opaque one darkens the corner a step; with both
//!   edges blocked the corner is fully dark, whatever the diagonal is.
//! - **Light** is the average of those voxels and the one right in front of
//!   the face, leaving out opaque ones (they hold no light) and the
//!   diagonal when both edges are blocked (light can't get through there).
//!
//! The shader blends the four corners bilinearly across the face, rather
//! than letting the GPU interpolate across the quad's two triangles. That
//! interpolation depends on which way the diagonal runs and shows up as
//! diagonal bands and creases; bilinear blending is symmetric, so every
//! arrangement of light and shadow comes out smooth. Each vertex carries its
//! own corner's values and the face's twist, from which the shader gets
//! the bilinear blend back exactly (see [`packed`]).
//!
//! # The vertices
//!
//! A vertex is packed into 20 bytes ([`packed`]): its voxel in the chunk,
//! which corner of which model face it is (an index into the model face
//! table, [`model_faces`], which holds where the corners sit in the voxel,
//! their texture coordinates, the face's normal and its texture), its
//! light and ambient occlusion, and a fluid face's height and flow.
//!
//! A face that glows ([`BakedFace::glow`]) is drawn at its level at least:
//! by default, every face of a block that gives off light at full
//! brightness; or those its `glows` names, as brightly as it says.

use std::cell::Cell;

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    platform::collections::HashMap,
    prelude::*,
    shape::Aabb3d,
};

use crate::lighting::placed::{Colors, Sample};
use crate::meshing::{
    connect,
    model_faces::FaceIndex,
    packed::{self, ATTRIBUTE_FLOW, ATTRIBUTE_PACKED, Place},
    scroll,
};
use defaria_core::{
    content::{
        Around, BakedFace, BlockState, Content, Direction, FULL_FLUID, Fluid, MAX_LIGHT, Render,
        SideTexture, Vertex,
    },
    light::{ChunkLight, Light, part_full_dim},
    world::{
        CHUNK_SIZE, Chunk, ChunkArray, ChunkCoord, FLUID_STEPS, FluidTop, VoxelFluid, axis_of,
        fluid_fall::{self, Fall, FallCell, Falls, SIDES, Shape},
        fluid_surface,
    },
};

/// The smallest difference in level between two neighbouring voxels of a
/// fluid, in units, that its surface is drawn flowing across: smaller,
/// and it's level enough to look still.
pub const DRAWN_FLOW: u16 = 8;

/// What lies outside every loaded chunk, as the mesh sees it: open air in
/// full sky light, so faces at the edge of the world are lit.
const OPEN_SKY: Light = Light::new(MAX_LIGHT, [0; 3]);
/// How many cells under the air above it a tile piece's sides are drawn
/// down to (see [`Neighborhood::of_piece`]).
pub const SKIRT: i32 = 2;

/// Where `face` (of a block from 0 to 1 high) is once squeezed to run from
/// the bottom up to `top`, as the shader draws a fluid's faces: for
/// shading it, sorting it and its mesh's bounds. Its texture coordinates
/// are left alone; a fluid's come from where it is.
fn cut_face(face: &BakedFace, top: &FluidTop) -> BakedFace {
    let vertices = face
        .vertices
        .iter()
        .map(|vertex| Vertex {
            pos: vertex.pos.with_y(vertex.pos.y * top.at_vertex(vertex.pos)),
            uv: vertex.uv,
        })
        .collect();
    BakedFace {
        vertices,
        ..face.clone()
    }
}

pub use defaria_core::world::MARGIN;
/// Each voxel's flow in a [`Neighborhood`], by its index, worked out once:
/// the corners of several faces average it. Made with the first fluid
/// face, so chunks without fluid don't pay for it.
type FlowCache = Option<Vec<Option<scroll::Flow>>>;

/// Voxels along each axis of a [`Neighborhood`].
const PADDED: usize = CHUNK_SIZE + 2 * MARGIN as usize;

/// A chunk's blocks, fluid and light and the [`MARGIN`] voxels around it,
/// copied out for meshing. Positions are chunk-local, from `-MARGIN` to
/// [`CHUNK_SIZE`]` + MARGIN - 1`.
#[derive(Debug, Clone)]
pub(super) struct Neighborhood {
    blocks: Vec<BlockState>,
    light: Vec<Sample>,
    /// Each voxel's fluid, and the height it's drawn at (see
    /// [`Chunk::fluid_step_at`]).
    fluids: Vec<(Option<VoxelFluid>, u16)>,
    /// The two halves of each voxel of the middle chunk holding two, by
    /// position: what's drawn there (see [`Chunk::halves_at`]).
    halves: HashMap<IVec3, [BlockState; 2]>,
    /// The voxels whose faces are drawn, from the first corner to the
    /// second (excluded): all the middle chunk's unless a piece of it (see
    /// [`Self::of_piece`]).
    drawn: Option<(IVec3, IVec3)>,
    /// The falls in the middle chunk and one voxel around it (see
    /// [`fluid_fall`]): until [`Self::build`] finds the rest, only those
    /// in the layer above it, which can begin far further up.
    falls: HashMap<IVec3, Fall>,
    /// Thin opaque falls two cells out, seen only by walls facing a pool.
    /// Their light can come from beyond the copied neighbourhood.
    outer_thin: Vec<(IVec3, Sample)>,
}

/// A thin fall leaves its voxel open to light from beside it.
fn fall_light(pos: IVec3, dim: u8, read: impl Fn(IVec3) -> Sample) -> Sample {
    SIDES.into_iter().fold(read(pos), |light, side| {
        light.max(read(pos + side).borrowed(dim))
    })
}

impl Neighborhood {
    /// Copies the chunk at offset zero from `chunk` and the edges of the
    /// chunks around it, by their offset (each coordinate -1, 0 or 1). A
    /// chunk that isn't there reads as open sky.
    #[cfg(test)]
    pub fn gather<'a>(chunk: impl Fn(IVec3) -> Option<(&'a Chunk, &'a ChunkLight)>) -> Self {
        Self::gather_tinted(chunk, |_| None)
    }

    pub fn gather_tinted<'a>(
        chunk: impl Fn(IVec3) -> Option<(&'a Chunk, &'a ChunkLight)>,
        colors: impl Fn(IVec3) -> Option<&'a Colors>,
    ) -> Self {
        let chunks: [_; 27] = std::array::from_fn(|i| {
            let i = i as i32;
            let offset = IVec3::new(i % 3, i / 3 % 3, i / 9) - IVec3::ONE;
            chunk(offset).map(|(c, l)| (c, l, colors(offset)))
        });
        // A padded row runs through three chunks. Split its y and z
        // once, then read consecutive x indices within each chunk.
        let size = CHUNK_SIZE as i32;
        let range = -MARGIN..size + MARGIN;
        let mut neighborhood = Self::with_capacity();
        for y in range.clone() {
            for z in range.clone() {
                let (offset, local) = ChunkCoord::split(IVec3::new(0, y, z));
                let first = ((offset.0.y + 1) * 3 + (offset.0.z + 1) * 9) as usize;
                let spans = [size - MARGIN..size, 0..size, 0..MARGIN];
                for (i, span) in spans.into_iter().enumerate() {
                    neighborhood.copy_span(chunks[first + i], local, span);
                }
            }
        }
        if let Some((chunk, ..)) = chunks[13] {
            neighborhood.halves = chunk
                .halves()
                .map(|(index, halves)| (Chunk::position_of(index), halves))
                .collect();
        }
        neighborhood
    }

    /// Append part of a row, starting from the chunk-local row origin.
    fn copy_span(
        &mut self,
        source: Option<(&Chunk, &ChunkLight, Option<&Colors>)>,
        local: IVec3,
        span: std::ops::Range<i32>,
    ) {
        let Some((chunk, light, extra)) = source else {
            for _ in span {
                self.blocks.push(BlockState::AIR);
                self.light.push(OPEN_SKY.into());
                self.fluids.push((None, 0));
            }
            return;
        };
        let row = Chunk::index_of(local);
        for x in span.clone() {
            let index = row + x as usize;
            self.blocks.push(chunk.get_index(index));
            self.light
                .push(Sample::at(light.get(index), extra, local.with_x(x)));
        }
        if matches!(chunk.fluid_layer(), ChunkArray::Uniform((kind, _)) if kind.is_air()) {
            self.fluids
                .extend(std::iter::repeat_n((None, 0), span.len()));
        } else {
            for x in span {
                let pos = local.with_x(x);
                let fluid = chunk.fluid_at(pos);
                self.fluids
                    .push((fluid, fluid.map_or(0, |_| chunk.fluid_step_at(pos))));
            }
        }
    }

    /// Finds the falls coming into the chunk from above, which are followed
    /// up to where they begin, in the chunks that `chunk` gives by their
    /// offset, however far up.
    #[cfg(test)]
    pub fn gather_falls<'a>(
        &mut self,
        content: &Content,
        chunk: impl Fn(IVec3) -> Option<(&'a Chunk, &'a ChunkLight)>,
    ) {
        self.gather_tinted_falls(content, chunk, |_| None)
    }

    pub fn gather_tinted_falls<'a>(
        &mut self,
        content: &Content,
        chunk: impl Fn(IVec3) -> Option<(&'a Chunk, &'a ChunkLight)>,
        colors: impl Fn(IVec3) -> Option<&'a Colors>,
    ) {
        // The chunk last read: a fall is a run of voxels.
        let last = Cell::new((IVec3::ZERO, chunk(IVec3::ZERO)));
        let cell = |pos: IVec3| {
            let (coord, local) = ChunkCoord::split(pos);
            if last.get().0 != coord.0 {
                last.set((coord.0, chunk(coord.0)));
            }
            let chunk = last.get().1;
            chunk.map_or_else(FallCell::default, |(chunk, _)| {
                FallCell::of(content, chunk, local)
            })
        };
        let size = CHUNK_SIZE as i32;
        for z in -1..=size {
            for x in -1..=size {
                let pos = IVec3::new(x, size, z);
                if let Some(kind) = self.fluid(pos)
                    && let Some(fall) = (Falls { kind, cell }).find_within(pos, size)
                {
                    self.falls.insert(pos, fall);
                }
            }
        }

        // A wall samples one step past its pool. A thin fall there
        // needs its own neighbours, so read them while we still can.
        let Some((wall, _)) = chunk(IVec3::ZERO) else {
            return;
        };
        for side in SIDES {
            let Some((pool, _)) = chunk(side) else {
                continue;
            };
            if !super::lights_pool_wall(content, pool, wall, -side) {
                continue;
            }
            let across = IVec3::new(side.z.abs(), 0, side.x.abs());
            let edge = side.max(IVec3::ZERO) * (size - 1) + side * 2;
            for y in -1..=size {
                for along in -1..=size {
                    let pos = edge + IVec3::Y * y + across * along;
                    if let Some(kind) = self.fluid(pos)
                        && content.state(kind).is_opaque()
                        && (Falls { kind, cell })
                            .find_within(pos, size)
                            .is_some_and(|fall| fall.is_thin())
                    {
                        let light = fall_light(pos, self.face_dim(content, pos), |p| {
                            let (coord, local) = ChunkCoord::split(p);
                            chunk(coord.0).map_or(OPEN_SKY.into(), |(_, light)| {
                                Sample::at(light.at(local), colors(coord.0), local)
                            })
                        });
                        self.outer_thin.push((pos, light));
                    }
                }
            }
        }
    }

    /// Finds the falls in the middle chunk and around it, down from those
    /// [`Self::gather_falls`] found above it. Distant land has none: its
    /// voxels are too big to be drawn thinner.
    fn find_falls(&mut self, content: &Content) {
        if self.drawn.is_some() || self.fluids.iter().all(|(fluid, _)| fluid.is_none()) {
            return;
        }
        let size = CHUNK_SIZE as i32;
        for y in (-1..size).rev() {
            for z in -1..=size {
                for x in -1..=size {
                    let pos = IVec3::new(x, y, z);
                    let Some(kind) = self.fluid(pos) else {
                        continue;
                    };
                    let above = self.falls.get(&(pos + IVec3::Y)).copied();
                    let fall = self.falls_of(content, kind).at(pos, above);
                    if let Some(fall) = fall {
                        self.falls.insert(pos, fall);
                    }
                }
            }
        }
    }

    /// Lights the voxels that thin falls of opaque fluid leave open. The
    /// world keeps them dark, as if the fluid filled them, so they get the
    /// light of the brightest voxel beside them.
    fn light_falls(&mut self, content: &Content) {
        let thin = self.falls.iter().filter(|(_, fall)| fall.is_thin());
        let lit: Vec<_> = thin
            .filter(|&(&pos, _)| {
                let fluid = self.fluid(pos);
                fluid.is_some_and(|fluid| content.state(fluid).is_opaque())
            })
            .map(|(&pos, _)| {
                (
                    pos,
                    fall_light(pos, self.face_dim(content, pos), |p| self.light(p)),
                )
            })
            .collect();
        for (pos, light) in lit {
            self.light[Self::index(pos)] = light;
        }
    }

    /// The falls of the fluid `kind`, as far as the neighbourhood reaches.
    fn falls_of(&self, content: &Content, kind: BlockState) -> Falls<impl Fn(IVec3) -> FallCell> {
        let range = -MARGIN..CHUNK_SIZE as i32 + MARGIN;
        let cell = move |pos: IVec3| {
            if !pos.to_array().iter().all(|c| range.contains(c)) {
                return FallCell::default();
            }
            let (fluid, step) = self.fluids[Self::index(pos)];
            FallCell {
                fluid: fluid.map(|fluid| fluid.kind),
                step,
                room: content.state(self.block(pos)).fluid_room,
            }
        };
        Falls { kind, cell }
    }

    /// The faces of the `fall` of `fluid` at `pos`, as thick as what falls
    /// (see [`fluid_fall`]): all round it, but where it meets the fall
    /// beside it, above it or below it, or fluid standing there.
    fn falling_faces(
        &self,
        content: &Content,
        fluid: BlockState,
        pos: IVec3,
        fall: Fall,
        faces: &FaceIndex,
        builder: &mut MeshBuilder,
        opaque: &impl Fn(IVec3) -> bool,
    ) {
        let state = content.state(fluid);
        let top = self.fluid_top(content, fluid, pos);
        let covered = self.fluid(pos + IVec3::Y) == Some(fluid);
        let same = |at: IVec3| self.fluid(at) == Some(fluid);
        let find = |at: IVec3| self.falls.get(&at).copied().filter(|_| same(at));
        let boxes = fluid_fall::boxes(pos, fall, find, &top, covered);
        let index_of = |pos: Vec3| pos.to_array().map(|c| (c > 0.5) as usize);
        for fluid_fall::FallBox { against, corners } in boxes.into_iter().flatten() {
            for (index, model) in state.faces.iter().enumerate() {
                let (Some(side), Some(id)) = (model.cull, faces.id(fluid, index)) else {
                    continue;
                };
                let next = pos + side.normal();
                let upright = side.normal().y == 0;
                let there = find(next);
                // Whether the fall there has all of this box where they meet.
                let meets = there.is_none_or(|there| match against {
                    Some(against) => there.has_sheet(against) || there.shape == Shape::Full,
                    None => there.shape != Shape::Sheets,
                });
                if !upright && (same(next) && meets || side == Direction::Down && !fall.falling) {
                    continue;
                }
                let mut moved: Vec<Vec3> = model
                    .vertices
                    .iter()
                    .map(|v| {
                        let [x, y, z] = index_of(v.pos);
                        corners[x][y][z]
                    })
                    .collect();
                // Whether it lies in the voxel's side.
                let axis = axis_of(side.normal());
                let edge = if side.normal()[axis] > 0 { 1.0 } else { 0.0 };
                let flush = moved.iter().all(|v| (v[axis] - edge).abs() < 1e-3);
                if upright && flush && same(next) {
                    // To the top of the voxel, under more of the fluid, but
                    // where it only comes over its ledge here.
                    let tall = |at: IVec3, fall: Option<Fall>| {
                        let starts = |fall: Fall| against.is_some_and(|side| fall.starts(side));
                        same(at + IVec3::Y) && !fall.is_some_and(starts)
                    };
                    if meets && (tall(next, there) || !tall(pos, Some(fall))) {
                        continue;
                    }
                    if there.is_none_or(|there| !there.falling) {
                        // Only what's above the surface of what stands there.
                        let beside = self.fluid_top(content, fluid, next);
                        for (v, model) in moved.iter_mut().zip(&model.vertices) {
                            if model.pos.y < 0.5 {
                                let at = v.xz() - side.normal().xz().as_vec2();
                                let [x, _, z] = index_of(model.pos);
                                v.y = v.y.max(beside.at(at)).min(corners[x][1][z].y);
                            }
                        }
                    }
                }
                let hidden = if same(next) {
                    content.hides(fluid, self.block(next), side)
                } else {
                    self.hides(content, fluid, next, side)
                };
                if flush && hidden {
                    continue;
                }
                let face = BakedFace {
                    vertices: model
                        .vertices
                        .iter()
                        .zip(&moved)
                        .map(|(v, &pos)| Vertex { pos, uv: v.uv })
                        .collect(),
                    cull: None,
                    ..model.clone()
                };
                let flow = if upright {
                    scroll::to_uv(model.normal, Vec3::NEG_Y)
                } else {
                    Vec2::ZERO
                };
                let surface = FluidSurface {
                    flows: vec![flow; moved.len()],
                    flowing: upright,
                    places: moved.into_iter().map(Place::At).collect(),
                };
                // Lit from the voxel in front, as a whole block's face is:
                // its own is darkened by what's in it. Landing in an opaque
                // fluid, that's the voxel over it.
                let over = opaque(next) && !fall.falling;
                let shading = self.shade_beside(content, pos, model, next, over, opaque);
                for back in [false, true]
                    .into_iter()
                    .take(1 + state.double_sided as usize)
                {
                    builder.push(pos, id, &face, &shading, back, Some(&surface), 0);
                }
            }
        }
    }

    /// The voxels of `cells` from `min` to `max` (excluded), under open
    /// sky: a piece of a tile of distant land (see `far`). Outside it,
    /// each position reads as the piece's nearest cell, but open where
    /// that's ground within [`SKIRT`] cells of the air above it: so the
    /// piece's sides near the surface are drawn whatever's beside them
    /// (skirts, closing the step to land at another level of detail),
    /// while those deeper in the ground and in the sea aren't.
    /// `sky` gives each cell's sky light, by its position in the tile,
    /// and `beside` whether a cell just outside the tile is solid, where
    /// that's known: where it's open the tile's face there is drawn.
    pub fn of_piece(
        cells: &Chunk,
        min: IVec3,
        max: IVec3,
        sky: impl Fn(IVec3) -> u8,
        beside: impl Fn(IVec3) -> Option<bool>,
    ) -> Self {
        let size = CHUNK_SIZE as i32;
        let solid = |pos: IVec3| !cells.at(pos).is_air();
        // Within SKIRT cells of the air above (the space over the tile
        // counts as air).
        let near_air =
            |pos: IVec3| (1..=SKIRT).any(|up| pos.y + up >= size || !solid(pos + IVec3::Y * up));
        let mut piece = Self::with_steps(|pos| {
            let inside = pos.cmpge(min).all() && pos.cmplt(max).all();
            let at = if inside { pos } else { pos.clamp(min, max - 1) };
            let fluid = (cells.fluid_at(at), cells.fluid_step_at(at));
            let light = Light::new(sky(at), [0; 3]);
            // Open beside the piece: in the tile, where its cell is; past
            // the tile, where what's beside it says.
            let in_tile = pos.cmpge(IVec3::ZERO).all() && pos.cmplt(IVec3::splat(size)).all();
            let open_beside = match in_tile {
                true => !inside && !solid(pos),
                false => beside(pos) == Some(false),
            };
            if inside || fluid.0.is_some() || solid(at) && !near_air(at) && !open_beside {
                (cells.at(at), light, fluid)
            } else {
                (BlockState::AIR, light, (None, 0))
            }
        });
        piece.drawn = Some((min, max));
        piece
    }

    /// Puts two halves in the voxel at `pos`, whose block is the
    /// `combined` state for their axis.
    #[cfg(test)]
    pub fn with_halves(mut self, pos: IVec3, halves: [BlockState; 2]) -> Self {
        self.halves.insert(pos, halves);
        self
    }

    /// Fills every position from `voxel`, with no fluid.
    #[cfg(test)]
    pub fn from_fn(voxel: impl Fn(IVec3) -> (BlockState, Light)) -> Self {
        Self::with_fluid(|pos| {
            let (block, light) = voxel(pos);
            (block, light, None)
        })
    }

    /// Fills every position from `voxel`: its block (of the fixture),
    /// light and fluid, drawn at the amount's own height up the block's
    /// room.
    #[cfg(test)]
    pub fn with_fluid(voxel: impl Fn(IVec3) -> (BlockState, Light, Option<VoxelFluid>)) -> Self {
        Self::with_steps(|pos| {
            let (block, light, fluid) = voxel(pos);
            let room = defaria_core::content::fixture().state(block).fluid_room;
            let step = fluid.map_or(0, |fluid| {
                defaria_core::world::fluid_step(defaria_core::world::filled(fluid.amount, room))
            });
            (block, light, (fluid, step))
        })
    }

    /// Fills every position from `voxel`: its block, light, and its fluid
    /// with the height it's drawn at.
    fn with_steps<L: Into<Sample>>(
        voxel: impl Fn(IVec3) -> (BlockState, L, (Option<VoxelFluid>, u16)),
    ) -> Self {
        let mut neighborhood = Self::with_capacity();
        let range = -MARGIN..CHUNK_SIZE as i32 + MARGIN;
        for y in range.clone() {
            for z in range.clone() {
                for x in range.clone() {
                    let (block, level, fluid) = voxel(IVec3::new(x, y, z));
                    neighborhood.blocks.push(block);
                    neighborhood.light.push(level.into());
                    neighborhood.fluids.push(fluid);
                }
            }
        }
        neighborhood
    }

    fn with_capacity() -> Self {
        Self {
            blocks: Vec::with_capacity(PADDED.pow(3)),
            light: Vec::with_capacity(PADDED.pow(3)),
            fluids: Vec::with_capacity(PADDED.pow(3)),
            halves: HashMap::new(),
            drawn: None,
            falls: HashMap::new(),
            outer_thin: Vec::new(),
        }
    }

    fn index(pos: IVec3) -> usize {
        let p = (pos + IVec3::splat(MARGIN)).as_uvec3();
        debug_assert!(
            p.cmplt(UVec3::splat(PADDED as u32)).all(),
            "{pos} is outside"
        );
        ((p.y as usize * PADDED) + p.z as usize) * PADDED + p.x as usize
    }

    pub fn block(&self, pos: IVec3) -> BlockState {
        self.blocks[Self::index(pos)]
    }

    pub fn light(&self, pos: IVec3) -> Sample {
        self.light[Self::index(pos)]
    }

    /// The light a block face in front of `pos` is shaded with: the
    /// voxel's, less what fluid that doesn't fill it dims by how full it is
    /// drawn (see [`part_full_dim`]). Light leaves a part-full voxel's own
    /// light alone, so what sticks out of the fluid is lit as the air, but
    /// a face under it is under that much fluid; and it's as dim under a
    /// voxel nearly full as under a full one.
    fn face_light(&self, content: &Content, pos: IVec3) -> [u8; 4] {
        self.light(pos).levels(self.face_dim(content, pos))
    }

    fn face_dim(&self, content: &Content, pos: IVec3) -> u8 {
        let (Some(fluid), step) = self.fluids[Self::index(pos)] else {
            return 0;
        };
        if fluid.amount >= content.state(self.block(pos)).fluid_room {
            return 0;
        }
        part_full_dim(content.state(fluid.kind).light_filter, step, FLUID_STEPS)
    }

    /// Which fluid is at `pos`, if any.
    pub fn fluid(&self, pos: IVec3) -> Option<BlockState> {
        self.fluids[Self::index(pos)].0.map(|fluid| fluid.kind)
    }

    /// Whether the voxel at `next`, on the `side` of a face of `own`,
    /// hides it (see [`Content::hides`]): its block does, or its fluid,
    /// unless that's a fall thinner than the voxel.
    fn hides(&self, content: &Content, own: BlockState, next: IVec3, side: Direction) -> bool {
        content.hides(own, self.block(next), side)
            || self
                .fluid(next)
                .is_some_and(|fluid| content.hides(own, fluid, side))
                && !self.falls.get(&next).is_some_and(Fall::is_thin)
    }

    /// Whether the side `side` of a voxel of fluid shows past the same
    /// fluid in the voxel at `next` on that side: it's a fall thinner than
    /// its voxel, and has no sheet against the side.
    fn shows_past_fall(&self, next: IVec3, side: Direction) -> bool {
        let Some(fall) = self.falls.get(&next).filter(|fall| fall.falling) else {
            return false;
        };
        match side {
            Direction::Up => true,
            Direction::Down => false,
            _ => {
                let sheet = SIDES.iter().position(|&s| s == -side.normal());
                fall.is_thin() && !sheet.is_some_and(|sheet| fall.has_sheet(sheet))
            }
        }
    }

    /// The top of the fluid of block `fluid` at `pos` (see [`FluidTop`]),
    /// from the voxels around it, which are all in the neighbourhood for a
    /// voxel of the middle chunk. Each counts by how high its fluid is
    /// drawn, up the room its block leaves (see [`fluid_surface`]), so a
    /// slab in a pond slopes and meets the water around it like any voxel.
    fn fluid_top(&self, content: &Content, fluid: BlockState, pos: IVec3) -> FluidTop {
        let falls = self.falls_of(content, fluid);
        if self.drawn.is_none() {
            return falls.top(pos);
        }
        let height = |at| {
            let there = (falls.cell)(at);
            (there.fluid == Some(fluid)).then(|| fluid_surface(there.step, there.room))
        };
        FluidTop::of(pos, height, |_| false)
    }

    /// How high the fluid at `pos` stands, as flow measures it: its amount
    /// on top of the part of the voxel its block takes.
    fn fluid_level(&self, content: &Content, pos: IVec3) -> u16 {
        let (fluid, _) = self.fluids[Self::index(pos)];
        let room = content.state(self.block(pos)).fluid_room;
        fluid.map_or(0, |fluid| fluid.amount) + FULL_FLUID.saturating_sub(room)
    }

    /// Which way the fluid `kind` at `pos` flows (see [`scroll`]). Whether
    /// it flows at all goes by the amounts, as flow itself does, not by the
    /// heights drawn, which are sticky (a settled pool can be drawn a
    /// little uneven for good): it falls while the voxel below has room
    /// for it, and flows across toward neighbours holding the same fluid
    /// (waterlogged blocks among them) whose level is lower by as much as
    /// still counts as flowing (a `ripple`, and at least [`DRAWN_FLOW`]
    /// units). Flowing across, it runs down its drawn surface's slope, or
    /// toward those neighbours where the surface is level.
    fn fluid_flow(
        &self,
        content: &Content,
        kind: BlockState,
        fluid: &Fluid,
        pos: IVec3,
    ) -> scroll::Flow {
        let below = pos - IVec3::Y;
        let room_below = content.state(self.block(below)).fluid_room;
        let falling = match self.fluids[Self::index(below)].0 {
            None => room_below > 0,
            Some(there) => there.kind == kind && there.amount < room_below,
        };
        let level = fluid.ripple.max(DRAWN_FLOW) as f32;
        let here = self.fluid_level(content, pos) as f32;
        let toward: Vec3 = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
            .into_iter()
            .filter(|&side| self.fluid(pos + side) == Some(kind))
            .map(|side| (side, here - self.fluid_level(content, pos + side) as f32))
            .filter(|(_, drop)| drop.abs() >= level)
            .map(|(side, drop)| side.as_vec3() * drop / FULL_FLUID as f32)
            .sum();
        let downhill = if toward == Vec3::ZERO {
            Vec3::ZERO
        } else {
            // Down the slope: the corners' heights fall this much across
            // the voxel in X and in Z.
            let top = self.fluid_top(content, kind, pos);
            let slope = Vec3::new(
                top.corner(0, 0) + top.corner(0, 1) - top.corner(1, 0) - top.corner(1, 1),
                0.0,
                top.corner(0, 0) + top.corner(1, 0) - top.corner(0, 1) - top.corner(1, 1),
            ) / 2.0;
            if slope.length() > 1e-3 { slope } else { toward }
        };
        scroll::Flow { falling, downhill }
    }

    /// The faces of the fluid `fluid` at `pos`, and their backs if it's
    /// double-sided, cut to its surface (see [`FluidTop`]):
    ///
    /// - its top, unless the same fluid is above it; a full block high,
    ///   it's hidden as any face is ([`Content::hides`]);
    /// - each side up to the corners of its top, unless the same fluid is
    ///   next to it, whose top meets this one's at the same corners;
    ///   anything else hides it as usual, the block there or its fluid, but
    ///   a fluid only up to its own top;
    /// - its bottom, unless the same fluid is below it.
    ///
    /// A side the voxel's own block covers (a slab's bottom) has no face:
    /// the block's is there.
    fn fluid_faces(
        &self,
        content: &Content,
        fluid: BlockState,
        pos: IVec3,
        faces: &FaceIndex,
        builder: &mut MeshBuilder,
        opaque: &impl Fn(IVec3) -> bool,
        flows: &mut FlowCache,
    ) {
        let state = content.state(fluid);
        let block = content.state(self.block(pos));
        let Some(definition) = &state.fluid else {
            return;
        };
        if let Some(&fall) = self.falls.get(&pos) {
            self.falling_faces(content, fluid, pos, fall, faces, builder, opaque);
            if fall.falling {
                return;
            }
            // The rest is what it lands in.
        }
        // Built only once a face shows: most of a sea shows none.
        let mut top = None;
        for (index, face) in state.faces.iter().enumerate() {
            let Some(side) = face.cull else {
                continue;
            };
            let Some(id) = faces.id(fluid, index) else {
                continue;
            };
            let next = pos + side.normal();
            if block.occludes(side) {
                continue;
            }
            if self.fluid(next) == Some(fluid) && !self.shows_past_fall(next, side) {
                continue;
            }
            let top = *top.get_or_insert_with(|| self.fluid_top(content, fluid, pos));
            let model = face;
            // Where its corners are, if it isn't drawn from the bottom up.
            let mut places = None;
            let (face, shading) = if side == Direction::Up && !top.is_full() {
                // A lowered top lies inside the voxel, so nothing beside it
                // can hide it. It's still the surface the light above falls
                // on, so it's shaded from the voxel above, as a full top is
                // (the fluid's own voxel is darker by its light filter, and
                // the surface would darken the moment it dropped a step),
                // unless that voxel is solid.
                let cut = cut_face(face, &top);
                let shading = if opaque(next) {
                    BakedFace {
                        cull: None,
                        ..cut.clone()
                    }
                } else {
                    cut.clone()
                };
                (BakedFace { cull: None, ..cut }, shading)
            } else {
                let cut = cut_face(face, &top);
                if self.hides(content, fluid, next, side) {
                    let Some(over) = self.over_fluid(content, fluid, &cut, &top, next, side) else {
                        continue;
                    };
                    places = Some(over.vertices.iter().map(|v| Place::At(v.pos)).collect());
                    (over, model.clone())
                } else {
                    (cut.clone(), cut)
                }
            };
            // Each corner's flow, averaged over the voxels around it in
            // the face's plane holding the same fluid (waterlogged blocks
            // among them), in the face's texture coordinates.
            let normal = face.normal;
            let (a, b) = scroll::plane_axes(normal);
            let corners: Vec<Vec2> = model
                .vertices
                .iter()
                .map(|vertex| {
                    let around = |offset: IVec2| {
                        let at = pos + a * offset.x + b * offset.y;
                        (self.fluid(at) == Some(fluid)).then(|| {
                            let slot = &mut flows.get_or_insert_with(|| vec![None; PADDED.pow(3)])
                                [Self::index(at)];
                            let flow = *slot.get_or_insert_with(|| {
                                self.fluid_flow(content, fluid, definition, at)
                            });
                            scroll::face_vector(flow, normal)
                        })
                    };
                    let toward = scroll::corner_toward(normal, vertex.pos);
                    scroll::to_uv(normal, scroll::corner(around, toward))
                })
                .collect();
            // (Lit from over what hides the rest of it.)
            let over = places.is_some();
            let surface = FluidSurface {
                places: places.unwrap_or_else(|| {
                    let height = |v: &Vertex| Place::Height(top.at_vertex(v.pos));
                    model.vertices.iter().map(height).collect()
                }),
                flowing: corners.iter().any(|flow| flow.length() > 1e-3),
                flows: corners,
            };
            let shading = if over {
                self.shade_beside(content, pos, model, next, true, opaque)
            } else {
                self.shade_face(content, pos, &shading, opaque, None)
            };
            for back in [false, true]
                .into_iter()
                .take(1 + state.double_sided as usize)
            {
                builder.push(pos, id, &face, &shading, back, Some(&surface), 0);
            }
        }
    }

    /// Shades `model`, a face of a fluid at `pos` with the voxel at `next`
    /// in front of it: lit from there, or from the voxel `over` that, where
    /// what's in it is opaque. If the voxel it'd be lit from is opaque too,
    /// it's lit from the one on its own side of that, or under a roof over
    /// both, from its own.
    fn shade_beside(
        &self,
        content: &Content,
        pos: IVec3,
        model: &BakedFace,
        next: IVec3,
        over: bool,
        opaque: &impl Fn(IVec3) -> bool,
    ) -> FaceShading {
        let roofed = opaque(pos + IVec3::Y) && opaque(next + IVec3::Y);
        let front = if over && !roofed {
            IVec3::Y
        } else {
            IVec3::ZERO
        };
        let face = BakedFace {
            cull: model.cull.filter(|_| !opaque(next + front)),
            ..model.clone()
        };
        let mut shading = self.shade_face(content, pos + front, &face, opaque, None);
        // (The shader reads held lights beside `pos` or in it, and they don't
        // get into an opaque voxel.)
        shading.lit_from_front &= !over;
        shading
    }

    /// What shows of `face`, the side `side` of the fluid `own` cut to its
    /// `top`, over the other fluid in the voxel at `next` that hides it:
    /// from that one's surface up. `None` where that's nothing, or the
    /// block there hides it.
    fn over_fluid(
        &self,
        content: &Content,
        own: BlockState,
        face: &BakedFace,
        top: &FluidTop,
        next: IVec3,
        side: Direction,
    ) -> Option<BakedFace> {
        let fluid = self.fluid(next)?;
        let falls = self.falls.get(&next).is_some_and(|fall| fall.falling);
        if falls || side.normal().y != 0 || content.hides(own, self.block(next), side) {
            return None;
        }
        let surface = self.fluid_top(content, fluid, next);
        let mut shows = false;
        let vertices = (face.vertices.iter())
            .map(|v| {
                let beside = surface.at_vertex(v.pos - side.normal().as_vec3());
                let top = top.at_vertex(v.pos);
                shows |= top > beside;
                Vertex {
                    pos: v.pos.with_y(v.pos.y.max(beside.min(top))),
                    uv: v.uv,
                }
            })
            .collect();
        shows.then(|| BakedFace {
            vertices,
            ..face.clone()
        })
    }

    /// Adds the faces of the two halves in the voxel at `pos` (whose
    /// block is the `combined` state for their axis): each half's own,
    /// but those between the two, culled against the neighbours as the
    /// half's own would be.
    fn half_faces(
        &self,
        content: &Content,
        pos: IVec3,
        halves: [BlockState; 2],
        faces: &FaceIndex,
        builders: &mut [MeshBuilder; 3],
        opaque: &impl Fn(IVec3) -> bool,
    ) {
        for half in halves {
            let builder = &mut builders[content.state(half).render as usize];
            for (index, face) in content.outer_faces(half) {
                if face.hidden_by(|side| self.hides(content, half, pos + side.normal(), side)) {
                    continue;
                }
                let Some(id) = faces.id(half, index) else {
                    continue;
                };
                let shading = self.shade_block_face(content, pos, face, opaque, None);
                let pieces = self.pieces(content, pos, half, face);
                builder.push(pos, id, face, &shading, false, None, pieces);
            }
        }
    }

    /// Builds the meshes of every voxel's model faces in the middle chunk,
    /// and its fluid's, one per way faces are drawn (see [`Render`]),
    /// leaving out each face its neighbour on its `cull` side hides (see
    /// [`Content::hides`]), with ambient occlusion and light at every
    /// corner. `faces` is the model face table built from `content`.
    pub fn build(mut self, content: &Content, faces: &FaceIndex) -> ChunkMeshes {
        self.find_falls(content);
        self.light_falls(content);
        let mut opaque: Vec<bool> = self
            .blocks
            .iter()
            .zip(&self.fluids)
            .map(|(&block, (fluid, _))| {
                content.state(block).is_opaque()
                    || fluid.is_some_and(|fluid| content.state(fluid.kind).is_opaque())
            })
            .collect();
        for (&pos, _) in self.falls.iter().filter(|(_, fall)| fall.is_thin()) {
            // It leaves the rest of its voxel open.
            opaque[Self::index(pos)] = content.state(self.block(pos)).is_opaque();
        }
        for &(pos, light) in &self.outer_thin {
            self.light[Self::index(pos)] = light;
            opaque[Self::index(pos)] = content.state(self.block(pos)).is_opaque();
        }
        let opaque_at = |pos: IVec3| opaque[Self::index(pos)];

        let mut builders: [MeshBuilder; 3] = Default::default();
        let mut flows = None;
        // Only translucent faces are sorted.
        builders[Render::Translucent as usize].sorted = true;
        for (x, y, z) in Chunk::positions() {
            let pos = IVec3::new(x as i32, y as i32, z as i32);
            if let Some((min, max)) = self.drawn
                && !(pos.cmpge(min).all() && pos.cmplt(max).all())
            {
                continue;
            }
            if let Some(fluid) = self.fluid(pos) {
                let builder = &mut builders[content.state(fluid).render as usize];
                self.fluid_faces(content, fluid, pos, faces, builder, &opaque_at, &mut flows);
            }
            let voxel = self.block(pos);
            if voxel.is_air() {
                continue;
            }
            if let Some(halves) = self.halves.get(&pos) {
                self.half_faces(content, pos, *halves, faces, &mut builders, &opaque_at);
                continue;
            }
            let state = content.state(voxel);
            let builder = &mut builders[state.render as usize];
            let surface = self.block_surface(content, pos, &opaque_at);
            // Its own faces, then those of its parts drawn by the blocks
            // next to it, numbered after its own in the face table.
            let own = state.faces.iter().enumerate();
            let around = if content.reads_around(voxel) {
                Around::read(|side| self.block(pos + side.normal()))
            } else {
                Around::AIR
            };
            let by_next = content
                .next_faces(voxel, &around)
                .map(|(index, face)| (state.faces.len() + index, face));
            for (index, face) in own.chain(by_next) {
                if face.hidden_by(|side| self.hides(content, voxel, pos + side.normal(), side)) {
                    continue;
                }
                let Some(id) = faces.id(voxel, index) else {
                    continue;
                };
                let shading = self.shade_block_face(content, pos, face, &opaque_at, surface);
                let pieces = self.pieces(content, pos, voxel, face);
                for back in [false, true]
                    .into_iter()
                    .take(1 + state.double_sided as usize)
                {
                    builder.push(pos, id, face, &shading, back, None, pieces);
                }
            }
        }
        let [opaque, cutout, mut translucent] = builders;
        let faces = TranslucentFaces::new(
            std::mem::take(&mut translucent.sort_faces),
            translucent.vertices.len(),
        );
        ChunkMeshes {
            opaque: opaque.build(),
            cutout: cutout.build(),
            translucent: translucent.build(),
            translucent_faces: faces,
        }
    }

    /// The meshes, built with a model face table of their own, with what
    /// the shader would unpack from each vertex added as attributes of its
    /// own, for tests to read (see [`decoded`]).
    #[cfg(test)]
    pub fn meshes(&self, content: &Content) -> ChunkMeshes {
        let faces = super::model_faces::ModelFaces::new(content);
        let built = self.clone().build(content, &faces.index);
        let decode = |mesh: Mesh| decoded::with_attributes(mesh, &faces.index);
        ChunkMeshes {
            opaque: decode(built.opaque),
            cutout: decode(built.cutout),
            translucent: decode(built.translucent),
            translucent_faces: built.translucent_faces,
        }
    }

    /// The opaque mesh alone, for tests of meshes with nothing see-through.
    #[cfg(test)]
    pub fn mesh(&self, content: &Content) -> Mesh {
        self.meshes(content).opaque
    }

    /// Which piece each quarter of `face` (of block `own` at `pos`) shows,
    /// packed for the vertex (see [`connect`]): 0, its own look all over,
    /// unless its texture connects and it's on a side of its block. It
    /// joins a neighbour in its plane, along its texture, whose face on
    /// the same side shows the same texture, or which the texture's
    /// `with` matches, if that neighbour's face covers the whole side or
    /// is the same block in the same state (a slab beside a block doesn't
    /// join it, but two slabs alike do) and isn't hidden by what's in
    /// front of it (a block sticking out of a wall keeps the frame where
    /// it meets the wall).
    fn pieces(&self, content: &Content, pos: IVec3, own: BlockState, face: &BakedFace) -> u16 {
        let Some(connect) = content
            .textures
            .get(face.layer as usize)
            .and_then(|texture| texture.connect.as_ref())
        else {
            return 0;
        };
        let Some(side) = face.cull else {
            return 0;
        };
        let Some((right, down)) = connect::texture_axes(face) else {
            return 0;
        };
        let normal = side.normal();
        connect::pieces(|offset| {
            let at = pos + right * offset.x + down * offset.y;
            let block = self.block(at);
            let state = content.state(block);
            (state.side_texture(side) == SideTexture::One(face.layer) || connect.with(block))
                && (state.occludes(side) || block == own)
                && !self.hides(content, block, at + normal, side)
        })
    }

    /// A standing opaque fluid closes even the air above its surface
    /// to light. Thin falls have their own lighting (light_falls), and
    /// glowing fluids supply their own.
    fn block_surface(
        &self,
        content: &Content,
        pos: IVec3,
        opaque: &impl Fn(IVec3) -> bool,
    ) -> Option<BlockSurface> {
        let kind = self.fluid(pos)?;
        let fluid = content.state(kind);
        if !fluid.is_opaque()
            || fluid.emits_light()
            || self.falls.get(&pos).is_some_and(|fall| fall.falling)
        {
            return None;
        }
        let top = self.fluid_top(content, kind, pos);
        Some(BlockSurface {
            top,
            light: self.surface_light(content, pos, top, opaque),
        })
    }

    /// The overhead cell can be a dark pocket even when a window
    /// beside the film lets light in. Keep every opening for held lights.
    fn surface_light(
        &self,
        content: &Content,
        pos: IVec3,
        top: FluidTop,
        opaque: &impl Fn(IVec3) -> bool,
    ) -> SurfaceLight {
        let state = content.state(self.block(pos));
        let mut light = SurfaceLight::default();
        for (i, offset) in SIDES.into_iter().chain([IVec3::Y]).enumerate() {
            if top.is_full() && offset != IVec3::Y {
                continue;
            }
            let side = Direction::from_normal(offset).unwrap();
            if state.blocks_light(side) {
                continue;
            }
            let next = pos + offset;
            let block = content.state(self.block(next));
            if !opaque(next) && !block.blocks_light(side.opposite()) {
                light.openings |= 1 << i;
            } else {
                // A closed side lets only its own emission out, as in
                // LightTable::leaving. It stays closed to held lights.
                for source in [Some(block), self.fluid(next).map(|id| content.state(id))]
                    .into_iter()
                    .flatten()
                {
                    for (level, emitted) in
                        light
                            .emission
                            .iter_mut()
                            .zip(crate::lighting::placed::one_step(
                                source.light,
                                source.extended_light,
                            ))
                    {
                        *level = (*level).max(emitted);
                    }
                }
            }
        }
        light
    }

    /// Inset faces meet their own fluid. Walls and floors meet the
    /// fluid in front of them. A ceiling stays above the pool.
    fn shade_block_face(
        &self,
        content: &Content,
        pos: IVec3,
        face: &BakedFace,
        opaque: &impl Fn(IVec3) -> bool,
        inside: Option<BlockSurface>,
    ) -> FaceShading {
        let surface = match face.cull {
            None => inside,
            Some(Direction::Down) => None,
            Some(side) => self.block_surface(content, pos + side.normal(), opaque),
        };
        self.shade_face(content, pos, face, opaque, surface)
    }

    /// The light and ambient occlusion at a face's corners, packed for the
    /// vertex attributes.
    fn shade_face(
        &self,
        content: &Content,
        pos: IVec3,
        face: &BakedFace,
        opaque: &impl Fn(IVec3) -> bool,
        surface: Option<BlockSurface>,
    ) -> FaceShading {
        let mut corners = [CornerShading::default(); 4];
        let normal = face.normal.as_ivec3();
        let axis_aligned = normal.abs().element_sum() == 1 && normal.as_vec3() == face.normal;
        // A face on the block's boundary sees the voxel it faces; one inside
        // the block (no `cull`) sees the block's own voxel.
        let front = if face.cull.is_some() {
            pos + normal
        } else {
            pos
        };
        let exposure = surface.map(|s| s.exposure(face));
        for (corner, vertex) in face.vertices.iter().enumerate() {
            corners[corner] = if let Some(exposure) = &exposure {
                let local = vertex.pos - (front - pos).as_vec3();
                let mut lit = if exposure.light.openings != 0 && exposure.light.emission == [0; 3] {
                    CornerShading::default()
                } else {
                    let [r, g, b] = exposure.light.emission;
                    CornerShading::from_light([0, r, g, b], OPEN)
                };
                for (i, side) in SIDES.into_iter().chain([IVec3::Y]).enumerate() {
                    if exposure.light.openings & (1 << i) != 0 {
                        let sample = self.shade_corner(content, front + side, side, local, opaque);
                        for (level, other) in lit.light.iter_mut().zip(sample.light) {
                            *level = (*level).max(other);
                        }
                        lit.occlusion = lit.occlusion.max(sample.occlusion);
                    }
                }
                lit
            } else if axis_aligned {
                self.shade_corner(content, front, normal, vertex.pos, opaque)
            } else {
                // Inside its voxel at an angle, as a plant's quads are: lit
                // as the voxel, even where fluid stands part way up it.
                CornerShading::from_light(self.light(pos).levels(0), OPEN)
            };
        }
        // A triangle has no fourth corner: it's blended flat (see
        // `packed`), and corner 3 is left dark.
        let glow = (face.glow as f32 * LEVEL_STEP).round() as u8;
        for corner in &mut corners {
            for level in &mut corner.light[1..] {
                *level = glow.max(*level);
            }
            if face.glow == MAX_LIGHT {
                corner.occlusion = OPEN;
            }
        }
        FaceShading {
            light: corners.map(|c| u32::from_le_bytes(c.light)),
            occlusion: u32::from_le_bytes(corners.map(|c| c.occlusion)),
            lit_from_front: axis_aligned && front != pos,
            exposure,
        }
    }

    /// The light and ambient occlusion at one corner of a face whose front
    /// layer is at `front` (the voxel right in front of it), facing along
    /// the axis-aligned `normal`. `vertex` is the corner's position in its
    /// block.
    fn shade_corner(
        &self,
        content: &Content,
        front: IVec3,
        normal: IVec3,
        vertex: Vec3,
        opaque: &impl Fn(IVec3) -> bool,
    ) -> CornerShading {
        let axis = axis_of(normal);
        // Toward the corner along each of the face's two directions.
        let toward = |along: usize| {
            let mut step = IVec3::ZERO;
            step[along] = if vertex[along] < 0.5 { -1 } else { 1 };
            step
        };
        let (a, b) = (toward((axis + 1) % 3), toward((axis + 2) % 3));
        let (side_a, side_b, diagonal) = (front + a, front + b, front + a + b);
        let (blocked_a, blocked_b) = (opaque(side_a), opaque(side_b));
        let blocked_diagonal = opaque(diagonal);
        let occlusion = if blocked_a && blocked_b {
            0
        } else {
            OPEN - blocked_a as u8 - blocked_b as u8 - blocked_diagonal as u8
        };
        let lit = [
            (front, !opaque(front)),
            (side_a, !blocked_a),
            (side_b, !blocked_b),
            (diagonal, !blocked_diagonal && !(blocked_a && blocked_b)),
        ];
        let mut sum = [0u32; 4];
        let mut count = 0;
        for (voxel, _) in lit.iter().filter(|(_, open)| *open) {
            let light = self.face_light(content, *voxel);
            for (channel, total) in sum.iter_mut().enumerate() {
                *total += light[channel] as u32;
            }
            count += 1;
        }
        if count == 0 {
            // Every voxel around the corner is opaque: use the one in front.
            return CornerShading::from_light(self.face_light(content, front), occlusion);
        }
        CornerShading::from_sum(sum, count, occlusion)
    }
}

/// A chunk's meshes, one per [`Render`]. A mesh with no vertices has
/// nothing to draw.
pub(super) struct ChunkMeshes {
    pub opaque: Mesh,
    pub cutout: Mesh,
    /// Its faces are in no particular order until sorted with
    /// `translucent_faces`.
    pub translucent: Mesh,
    pub translucent_faces: TranslucentFaces,
}

#[cfg(test)]
impl ChunkMeshes {
    /// The mesh drawn the way `render` says.
    pub fn get(&self, render: Render) -> &Mesh {
        match render {
            Render::Opaque => &self.opaque,
            Render::Cutout => &self.cutout,
            Render::Translucent => &self.translucent,
        }
    }
}

/// A translucent mesh's faces, for drawing them back to front: blended
/// faces only look right drawn over everything behind them.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub(super) struct TranslucentFaces {
    faces: Vec<SortFace>,
    /// Whether the order can matter: false when every face lies in one
    /// plane (open water's surface, front and back), where no face is ever
    /// behind another.
    needs_sorting: bool,
    /// Vertices in the mesh, which say how wide its indices are.
    vertices: usize,
}

/// One face of a translucent mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SortFace {
    /// The middle of the face, chunk-local.
    center: Vec3,
    /// Where it sorts from: its middle, or a back's a little inside its
    /// block.
    sort_at: Vec3,
    /// Its plane's normal, either way round (pointing toward +X, or +Y,
    /// or +Z, whichever it has first), so a face and its back match.
    normal: Vec3,
    /// Its first vertex in the mesh.
    first: u32,
    /// Its triangles, from its first vertex.
    indices: &'static [u32],
}

impl TranslucentFaces {
    fn new(faces: Vec<SortFace>, vertices: usize) -> Self {
        let plane = |face: &SortFace| (face.normal, face.normal.dot(face.center));
        let needs_sorting = faces.first().is_some_and(|first| {
            let (normal, offset) = plane(first);
            faces.iter().any(|face| {
                let (n, d) = plane(face);
                n.distance(normal) > 1e-4 || (d - offset).abs() > 1e-4
            })
        });
        Self {
            // Open water would keep hundreds of faces it never sorts.
            faces: if needs_sorting { faces } else { Vec::new() },
            needs_sorting,
            vertices,
        }
    }

    /// Whether the faces' order can matter: see `needs_sorting`.
    pub fn needs_sorting(&self) -> bool {
        self.needs_sorting
    }

    /// The mesh's indices with its faces ordered farthest first from
    /// `eye`, chunk-local.
    pub fn indices_from(&self, eye: Vec3) -> Indices {
        let mut order: Vec<(f32, &SortFace)> = self
            .faces
            .iter()
            .map(|face| (face.sort_at.distance_squared(eye), face))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        indices(
            order
                .into_iter()
                .flat_map(|(_, face)| face.indices.iter().map(move |i| face.first + i))
                .collect(),
            self.vertices,
        )
    }
}

/// `list` as 16-bit indices if a mesh with `vertices` vertices allows, and
/// 32-bit ones otherwise.
fn indices(list: Vec<u32>, vertices: usize) -> Indices {
    if vertices <= 1 << 16 {
        Indices::U16(list.into_iter().map(|i| i as u16).collect())
    } else {
        Indices::U32(list)
    }
}

/// `normal` or its opposite, whichever points toward +X, or failing that
/// +Y, or failing that +Z.
fn either_way(normal: Vec3) -> Vec3 {
    let first = [normal.x, normal.y, normal.z]
        .into_iter()
        .find(|c| c.abs() > 1e-6)
        .unwrap_or(1.0);
    normal * first.signum()
}

/// What a fluid face has that a block's doesn't, by its model's vertices:
/// where each is (as high as the top stands there, see
/// `FluidTop::at_vertex`, or on a fall, see [`fluid_fall`]), and its flow
/// (see [`scroll`]).
struct FluidSurface {
    places: Vec<Place>,
    flows: Vec<Vec2>,
    /// Whether any corner flows.
    flowing: bool,
}

/// The vertex data of one chunk mesh, as it's built.
#[derive(Default)]
struct MeshBuilder {
    vertices: Vec<[u32; 4]>,
    flows: Vec<[i16; 2]>,
    indices: Vec<u32>,
    /// The faces' extent, chunk-local, for culling: the mesh has no
    /// positions Bevy could find it from.
    bounds: Option<(Vec3, Vec3)>,
    /// Whether to record `sort_faces`, for a translucent mesh.
    sorted: bool,
    sort_faces: Vec<SortFace>,
}

impl MeshBuilder {
    /// Adds a face of the block at `voxel` (model face `id`, drawn where
    /// `face` says), or its back: the same face facing the other way, with
    /// the front's light and shading, flagged so the shader draws it a hair
    /// farther away. A neighbour's face in the same plane (a slab's side
    /// beside water or lava) then wins the depth test, where they'd flicker
    /// otherwise. A fluid's face has its `surface`.
    fn push(
        &mut self,
        voxel: IVec3,
        id: u16,
        face: &BakedFace,
        shading: &FaceShading,
        back: bool,
        surface: Option<&FluidSurface>,
        pieces: u16,
    ) {
        let base = self.vertices.len() as u32;
        let count = face.vertices.len();
        let triangle = count == 3;
        let light: [[u8; 4]; 4] = shading.light.map(u32::to_le_bytes);
        let occlusion = shading.occlusion.to_le_bytes();
        let (light_twist, ao_twist) = if triangle {
            ([0; 4], 0)
        } else {
            (
                std::array::from_fn(|channel| {
                    packed::twist(light.map(|corner| corner[channel] as i32)) as i16
                }),
                packed::twist(occlusion.map(i32::from)) as i8,
            )
        };
        let origin = voxel.as_vec3();
        let mut center = Vec3::ZERO;
        for i in 0..count {
            // The back runs the other way round: the first vertex, then the
            // rest in reverse.
            let index = if back && i > 0 { count - i } else { i };
            let pos = origin + face.vertices[index].pos;
            center += pos;
            self.bounds = Some(match self.bounds {
                Some((min, max)) => (min.min(pos), max.max(pos)),
                None => (pos, pos),
            });
            let vertex = packed::Vertex {
                voxel: voxel.as_uvec3(),
                corner: index as u8,
                face: id,
                back,
                flowing: surface.is_some_and(|surface| surface.flowing),
                wrapped: surface.is_some(),
                lit_from_front: shading.lit_from_front,
                place: surface.map_or(Place::default(), |surface| surface.places[index]),
                pieces,
                openings: shading.exposure.as_ref().map_or(0, |e| e.light.openings),
                light: light[index],
                light_twist,
                ao: occlusion[index],
                ao_twist,
            };
            self.vertices.push(vertex.pack());
            let flow = if let Some(exposure) = &shading.exposure {
                exposure.heights[index] * 0.5
            } else {
                surface.map_or(Vec2::ZERO, |surface| surface.flows[index])
            };
            self.flows.push(
                flow.to_array()
                    .map(|f| (f.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16),
            );
        }
        self.indices.extend(face.indices().iter().map(|i| base + i));
        if self.sorted {
            let center = center / count as f32;
            self.sort_faces.push(SortFace {
                center,
                // A back sorts as if a little inside its block, nearer than
                // a neighbour's face in its plane, as the block's inside is
                // to someone in it: water blends over the glass it touches.
                sort_at: if back {
                    center - face.normal * BACK_SORT_DEPTH
                } else {
                    center
                },
                normal: either_way(face.normal),
                first: base,
                indices: face.indices(),
            });
        }
    }

    fn build(self) -> Mesh {
        let vertices = self.vertices.len();
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(ATTRIBUTE_PACKED, self.vertices)
        .with_inserted_attribute(ATTRIBUTE_FLOW, VertexAttributeValues::Snorm16x2(self.flows))
        .with_inserted_indices(indices(self.indices, vertices));
        mesh.final_aabb = self.bounds.map(|(min, max)| Aabb3d::from_min_max(min, max));
        mesh
    }
}

/// How far into its block a back face sorts from, in blocks (see
/// [`MeshBuilder::push`]).
const BACK_SORT_DEPTH: f32 = 0.01;

/// The ambient occlusion level of a corner with nothing around it.
const OPEN: u8 = 3;
/// A light level's step in the packed bytes: [`MAX_LIGHT`] packs to 255.
const LEVEL_STEP: f32 = u8::MAX as f32 / MAX_LIGHT as f32;

/// A block's opaque fluid surface and the air it can see past it.
#[derive(Clone, Copy)]
struct BlockSurface {
    top: FluidTop,
    light: SurfaceLight,
}

#[derive(Clone, Copy, Default)]
struct SurfaceLight {
    openings: u8,
    emission: [u8; 3],
}

/// What the shader needs to light the part of a face at or above the
/// surface, even where the face crosses the diagonal of the fluid's top.
struct Exposure {
    light: SurfaceLight,
    heights: [Vec2; 4],
}

impl BlockSurface {
    fn exposure(self, face: &BakedFace) -> Exposure {
        // The fluid box's top splits along x + z = 1. Extend each
        // triangle's plane over the whole face: signed height over a
        // plane interpolates exactly, even across a different diagonal.
        let [a, b, c, d] = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, z)| self.top.corner(x, z));
        let mut heights = [Vec2::ZERO; 4];
        let mut buried = true;
        let offset = face.cull.map_or(IVec3::ZERO, Direction::normal);
        for (h, v) in heights.iter_mut().zip(&face.vertices) {
            let local = v.pos - offset.as_vec3();
            let Vec3 { x, y, z } = local;
            *h = if offset.x != 0 || offset.z != 0 {
                // In the neighbour's coordinates the wall lies on one
                // edge. Its height is linear there, whichever triangle
                // the shader selects in the block's coordinates.
                Vec2::splat(y - self.top.at(local.xz()))
            } else {
                let near = a + (b - a) * x + (c - a) * z;
                let far = d + (c - d) * (1.0 - x) + (b - d) * (1.0 - z);
                Vec2::new(y - near, y - far)
            };
            buried &= y < a.min(b).min(c).min(d);
        }
        // Even a buried face needs the cutoff. A moving light may
        // enter this very voxel without reaching any of its neighbours.
        Exposure {
            light: if buried {
                SurfaceLight::default()
            } else {
                self.light
            },
            heights,
        }
    }
}

/// The light and ambient occlusion at a face's four corners, in order
/// round it: sky, red, green and blue bytes from the lowest, and the
/// levels a byte each from the lowest. A triangle's fourth corner is dark.
struct FaceShading {
    light: [u32; 4],
    occlusion: u32,
    /// Shaded from the voxel in front of it, not its own.
    lit_from_front: bool,
    exposure: Option<Exposure>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CornerShading {
    /// Sky, red, green and blue, 255 at [`MAX_LIGHT`].
    light: [u8; 4],
    occlusion: u8,
}

impl CornerShading {
    fn from_light(light: [u8; 4], occlusion: u8) -> Self {
        Self { light, occlusion }
    }

    /// The average of `count` voxels' light, from each channel's total.
    fn from_sum(sum: [u32; 4], count: u32, occlusion: u8) -> Self {
        Self {
            light: sum.map(|total| (total as f32 / count as f32).round() as u8),
            occlusion,
        }
    }
}

#[cfg(test)]
mod connect_tests;
#[cfg(test)]
mod decoded;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests;
