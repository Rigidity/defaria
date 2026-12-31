//! What the map shows of a column of blocks: the colour of the highest
//! one that covers it, seen from above, through any fluid over it.
//!
//! Colours are the blocks' own, averaged from the textures of their
//! upward faces, so whatever a mod adds is on the map with nothing to say
//! for it. What doesn't cover much of its square from above (a flower, a
//! torch, a wire) isn't: the ground under it is.

use bevy::{color::ColorToPacked, prelude::*};
use defaria_core::{
    content::{BlockState, Content, FULL_FLUID},
    world::{CHUNK_SIZE, Chunk, VoxelBlock},
};

use super::tile::Top;

/// The least of its square a block covers, from above, to be on the map.
const LEAST_COVER: f32 = 1.0 / 3.0;
/// The least of a block a fluid fills to be on the map, so rain wetting the
/// ground isn't.
const LEAST_FLUID: u16 = FULL_FLUID / 4;

/// How a block looks from above: its colour, and how much of what's under
/// it that hides, 0 to 1 (less than 1 for see-through ones).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    color: LinearRgba,
    opacity: f32,
}

/// Every block state's [`Look`], worked out as it's first asked for, from
/// one content and its textures.
#[derive(Debug, Default)]
pub struct Looks(Vec<Option<Option<Look>>>);

impl Looks {
    /// How `state` looks from above, or `None` if it doesn't cover enough
    /// to be on the map (air doesn't).
    pub fn of(&mut self, content: &Content, tiles: &[Vec<u8>], state: BlockState) -> Option<Look> {
        let index = usize::from(state.0);
        if index >= self.0.len() {
            self.0.resize(index + 1, None);
        }
        *self.0[index].get_or_insert_with(|| look(content, tiles, state))
    }
}

/// The colour of `state`'s upward faces, each counting for its area and
/// what isn't see-through of its texture.
fn look(content: &Content, tiles: &[Vec<u8>], state: BlockState) -> Option<Look> {
    // Even a wide mark lies flush on its support. It must not raise
    // the terrain or the altitude of a map waypoint by a whole voxel.
    if content.state(state).surface_detail {
        return None;
    }
    let (mut sum, mut cover, mut area) = (Vec3::ZERO, 0.0, 0.0);
    for face in &content.state(state).faces {
        if face.normal.y < 0.5 {
            continue;
        }
        let Some(tile) = tiles.get(face.layer as usize) else {
            continue;
        };
        let texels = tile.as_chunks::<4>().0;
        let (mut color, mut alpha) = (Vec3::ZERO, 0.0);
        for &[r, g, b, a] in texels {
            let a = f32::from(a) / 255.0;
            color += LinearRgba::from(Srgba::rgb_u8(r, g, b)).to_vec3() * a;
            alpha += a;
        }
        let share = area_from_above(face) / texels.len().max(1) as f32;
        sum += color * share;
        cover += alpha * share;
        area += share * texels.len() as f32;
    }
    // Faces across the whole square over one another count as one, of their
    // average cover.
    (cover / area.max(1.0) >= LEAST_COVER).then(|| Look {
        color: LinearRgba::from_vec3(sum / cover),
        opacity: cover / area,
    })
}

/// How much of its block's square a face covers, from above.
fn area_from_above(face: &defaria_core::content::BakedFace) -> f32 {
    let corner = |i: u32| face.vertices[i as usize].pos.xz();
    (face.indices().chunks(3))
        .map(|triangle| {
            let [a, b, c] = [
                corner(triangle[0]),
                corner(triangle[1]),
                corner(triangle[2]),
            ];
            (b - a).perp_dot(c - a).abs() / 2.0
        })
        .sum()
}

/// The tops of a chunk column's columns, by `z` then `x`: `None` for one
/// with nothing to tell (no ground among its chunks, or ground up to the
/// top of what's loaded, where there may be more above).
///
/// `chunks` are those loaded, the highest first, by their height in
/// chunks. Where some are missing between two, the lower starts afresh.
pub fn tops(
    chunks: &[(i32, &Chunk)],
    mut look: impl FnMut(BlockState) -> Option<Look>,
) -> [[Option<Top>; CHUNK_SIZE]; CHUNK_SIZE] {
    let mut out = [[None; CHUNK_SIZE]; CHUNK_SIZE];
    for (z, row) in out.iter_mut().enumerate() {
        for (x, top) in row.iter_mut().enumerate() {
            *top = column_top(chunks, x as i32, z as i32, &mut look);
        }
    }
    out
}

fn column_top(
    chunks: &[(i32, &Chunk)],
    x: i32,
    z: i32,
    look: &mut impl FnMut(BlockState) -> Option<Look>,
) -> Option<Top> {
    let size = CHUNK_SIZE as i32;
    // The highest thing found, and the fluids and see-through blocks over
    // the ground so far: their colour, and how much they let through.
    let mut height: Option<i32> = None;
    let mut over = Vec3::ZERO;
    let mut through = 1.0f32;
    let mut above: Option<i32> = None;
    let finish = |height: i32, color: Vec3| {
        Some(Top {
            color: Srgba::from(LinearRgba::from_vec3(color)).to_u8_array_no_alpha(),
            height: height.clamp(i16::MIN.into(), i16::MAX.into()) as i16,
        })
    };
    for &(chunk_y, chunk) in chunks {
        // The chunk above isn't here.
        let fresh = above != Some(chunk_y + 1);
        above = Some(chunk_y);
        if fresh && let Some(height) = height {
            // The bottom of the water isn't here: as deep as it is.
            return finish(height, over / (1.0 - through));
        }
        if chunk.voxels().uniform() == Some(BlockState::AIR)
            && (chunk.fluid_layer().uniform()).is_some_and(|(kind, _)| kind.is_air())
        {
            continue;
        }
        for y in (0..size).rev() {
            let local = IVec3::new(x, y, z);
            let fluid = (chunk.fluid_at(local))
                .filter(|fluid| fluid.amount >= LEAST_FLUID)
                .and_then(|fluid| look(fluid.kind));
            let block = match chunk.block_at(local) {
                VoxelBlock::One(state) => look(state),
                // The higher half, if it's one over the other.
                VoxelBlock::Halves([low, high]) => look(high).or_else(|| look(low)),
            };
            for seen in [fluid, block].into_iter().flatten() {
                if fresh && y == size - 1 && height.is_none() {
                    // Up to the top of what's here: there may be more.
                    return None;
                }
                height.get_or_insert(chunk_y * size + y);
                over += seen.color.to_vec3() * (seen.opacity * through);
                through *= 1.0 - seen.opacity;
                // What's under hardly shows any more.
                if through < 0.04 {
                    return finish(height?, over / (1.0 - through));
                }
            }
        }
    }
    finish(height?, over / (1.0 - through))
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{
        content::{block, fixture},
        world::VoxelFluid,
    };

    /// Every texture one flat colour, by its number, opaque but for the
    /// water's.
    fn flat_tiles(content: &Content) -> Vec<Vec<u8>> {
        let water = content.state(block("water")).faces[0].layer;
        (0..content.textures.len())
            .map(|i| {
                let alpha = if i as u32 == water { 128 } else { 255 };
                [i as u8, 100, 255 - i as u8, alpha].repeat(256)
            })
            .collect()
    }

    fn map(chunks: &[(i32, &Chunk)]) -> [[Option<Top>; CHUNK_SIZE]; CHUNK_SIZE] {
        let content = fixture();
        let tiles = flat_tiles(content);
        let mut looks = Looks::default();
        tops(chunks, |state| looks.of(content, &tiles, state))
    }

    /// The colour of `name`'s top face, as [`flat_tiles`] has it.
    fn color(name: &str) -> [u8; 3] {
        let content = fixture();
        let faces = &content.state(block(name)).faces;
        let up = faces.iter().find(|face| face.normal.y > 0.5).unwrap();
        [up.layer as u8, 100, 255 - up.layer as u8]
    }

    fn close(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1)
    }

    /// The highest block that covers its square is a column's top, in
    /// whichever chunk it is; a tuft on it isn't, and a slab is.
    #[test]
    fn the_top_is_the_highest_block_that_covers_its_square() {
        let mut low = Chunk::default();
        low.set(3, 4, 5, block("stone"));
        low.set(3, 5, 5, block("soil"));
        low.set(3, 6, 5, block("tuft"));
        low.set(6, 1, 7, block("stone"));
        low.set(6, 2, 7, block("trace"));
        low.set(8, 1, 7, block("stone"));
        low.set(8, 9, 7, block("slab(stone)"));
        let high = Chunk::default();
        let tops = map(&[(-1, &high), (-2, &low)]);
        let top = tops[5][3].unwrap();
        assert_eq!(top.height, -32 + 5);
        assert!(close(top.color, color("soil")), "{top:?}");
        assert_eq!(tops[7][6].unwrap().height, -32 + 1);
        assert!(close(tops[7][6].unwrap().color, color("stone")));
        assert_eq!(tops[7][8].unwrap().height, -32 + 9);
        assert_eq!(tops[0][0], None, "nothing there");
    }

    /// Faces over one another cover no more than one of them: a thing made
    /// of slices of an image is on the map only if the image covers enough.
    #[test]
    fn stacked_faces_cover_no_more_than_one() {
        let slice = |y: f32| {
            format!(
                "{{ texture: 'all', vertices: [
                    {{ pos: [0, {y}, 1], uv: [0, 1] }}, {{ pos: [1, {y}, 1], uv: [1, 1] }},
                    {{ pos: [1, {y}, 0], uv: [1, 0] }}, {{ pos: [0, {y}, 0], uv: [0, 0] }},
                ] }}"
            )
        };
        let faces = [0.125, 0.25, 0.375, 0.5].map(slice).join(", ");
        let content = defaria_core::testing::test_content(&[
            (
                "models/slices.json5",
                &format!("{{ slots: {{ all: null }}, occludes: [], faces: [{faces}] }}"),
            ),
            (
                "blocks/slices.json5",
                "{ name: 'Slices', model: 'slices', render: 'cutout', textures: { all: 'fixture:moss' } }",
            ),
        ]);
        let state = content.default_state("test:slices").unwrap();
        // Tiles with their first `rows` of 16 opaque.
        let seen = |rows: usize| {
            let tile = [
                [90, 90, 90, 255].repeat(16 * rows),
                vec![0; 64 * (16 - rows)],
            ]
            .concat();
            look(&content, &vec![tile; content.textures.len()], state)
        };
        assert_eq!(seen(4), None, "a quarter of the square");
        let half = seen(8).expect("half the square is on the map");
        assert!((half.opacity - 0.5).abs() < 1e-4, "{half:?}");
    }

    /// Ground in the highest voxel loaded may have more over it, so it
    /// tells nothing, until the chunk above is there.
    #[test]
    fn ground_up_to_the_top_of_whats_loaded_tells_nothing() {
        let rock = Chunk::filled(block("stone"));
        assert_eq!(map(&[(0, &rock)])[0][0], None);
        let air = Chunk::default();
        let top = map(&[(1, &air), (0, &rock)])[0][0].unwrap();
        assert_eq!(top.height, 15);
        // Nor does it under a gap.
        assert_eq!(map(&[(5, &air), (0, &rock)])[0][0], None);
    }

    /// Water shows the ground through it, less the deeper it is, and its
    /// surface is the column's height.
    #[test]
    fn water_hides_the_ground_by_its_depth() {
        let pond = |depth: i32| {
            let mut chunk = Chunk::filled(BlockState::AIR);
            chunk.set(0, 1, 0, block("stone"));
            for y in 0..depth {
                let water = Some(VoxelFluid::full(block("water")));
                chunk.set_fluid_at(IVec3::new(0, 2 + y, 0), water, FULL_FLUID);
            }
            map(&[(0, &chunk)])[0][0].unwrap()
        };
        let (dry, shallow, deep) = (pond(0), pond(1), pond(9));
        assert_eq!([dry.height, shallow.height, deep.height], [1, 2, 10]);
        assert!(close(dry.color, color("stone")));
        assert!(close(deep.color, color("water")), "{deep:?}");
        let from_water = |top: Top| top.color[0].abs_diff(color("water")[0]);
        assert!(from_water(shallow) > 0 && from_water(shallow) < from_water(dry));
    }

    /// Ground wet with rain looks as it does dry.
    #[test]
    fn a_film_of_water_isnt_on_the_map() {
        let mut chunk = Chunk::default();
        chunk.set(0, 1, 0, block("stone"));
        let dry = map(&[(0, &chunk)])[0][0];
        let film = VoxelFluid {
            amount: 50,
            ..VoxelFluid::full(block("water"))
        };
        chunk.set_fluid_at(IVec3::new(0, 2, 0), Some(film), FULL_FLUID);
        assert_eq!(map(&[(0, &chunk)])[0][0], dry);
    }
}
