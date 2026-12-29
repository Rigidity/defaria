//! The meshes the hand and what it holds are drawn with, built on the CPU
//! from the block texture's tiles: plain data in, a [`Mesh`] and the
//! pixels of the texture it samples out.
//!
//! - A block is its default state's baked model (any shape: a slab, a
//!   plant's crossed faces), textured from an atlas of the tiles its
//!   faces use, side by side.
//! - An item with a texture of its own is that tile extruded: each opaque
//!   pixel's square on the front and back, and an edge a pixel deep where
//!   it meets a clear one or the tile's edge, all coloured by that pixel.
//!   They share their corners, so nothing behind shows through between them.
//! - The hand and arm are boxes, each of one colour.
//!
//! Each face is shaded by which way it faces, in its vertex colours, as
//! item icons are (`ui::icon::raster::shade`); the light where the player
//! stands tints the whole material (`hand`).

use bevy::{
    asset::RenderAssetUsages,
    camera::primitives::MeshAabb,
    image::{ImageSampler, ImageSamplerDescriptor},
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use crate::block_texture::{TILE_SIZE, placeholder};
use crate::ui::icon::raster::shade;
use defaria_core::content::{BakedFace, Content, HandBox, ItemState};

/// A mesh and the texture it samples: `width` by `height` sRGB RGBA8
/// pixels, rows top first.
#[derive(Debug, Clone)]
pub struct Textured {
    pub mesh: Mesh,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Textured {
    /// The texture, sampled nearest so its pixels stay crisp.
    pub fn image(&self) -> Image {
        let mut image = Image::new(
            Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            self.pixels.clone(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
        image
    }

    /// The least and most corners of a box round what's drawn.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let bounds = self.mesh.get_aabb().unwrap_or_default();
        (bounds.min().into(), bounds.max().into())
    }
}

/// How what `item` is drawn with (its model, or its icon) treats its
/// texture's alpha: a translucent block blends with what's behind it, as
/// it does placed; anything else is cut out.
pub fn alpha_mode(content: &Content, item: ItemState) -> AlphaMode {
    use defaria_core::content::Render;
    let block = (content.item_states.get(item.0 as usize))
        .filter(|info| info.texture.is_none())
        .and_then(|info| info.block);
    match block.map(|block| content.state(block).render) {
        Some(Render::Translucent) => AlphaMode::Blend,
        _ => AlphaMode::Mask(0.5),
    }
}

/// How `item` is drawn as a thing in the world, from the block texture's
/// `tiles`: an item with a texture of its own is that tile [`extruded`];
/// one that places a block is the block's model ([`block`]), and `true`
/// says so. An item no mod defines is the [`placeholder`] tile. `None` for
/// one with neither, or whose tiles aren't there. (The same rule as item
/// icons.)
pub fn item(content: &Content, tiles: &[Vec<u8>], item: ItemState) -> Option<(Textured, bool)> {
    item_with(content, tiles, item, extruded)
}

/// As [`item`], with the orientation of a textured item chosen by the caller.
pub(crate) fn item_with(
    content: &Content,
    tiles: &[Vec<u8>],
    item: ItemState,
    extruded: impl FnOnce(&[u8]) -> Option<Textured>,
) -> Option<(Textured, bool)> {
    if item == ItemState::MISSING {
        return Some((extruded(&placeholder())?, false));
    }
    let info = content.item_states.get(item.0 as usize)?;
    if let Some(layer) = info.texture {
        Some((extruded(tiles.get(layer as usize)?)?, false))
    } else {
        let block = info.block?;
        Some((self::block(&content.state(block).faces, tiles)?, true))
    }
}

/// How `item` is drawn in hand: as [`item`] has it, but with its tile
/// turned over if it's one that's held so (`flip_in_hand`).
pub fn in_hand(content: &Content, tiles: &[Vec<u8>], item: ItemState) -> Option<(Textured, bool)> {
    let info = content.item_states.get(item.0 as usize);
    let flipped = info.and_then(|info| {
        let item = &content.items[info.item];
        let tile = tiles.get(info.texture? as usize)?;
        (item.flip_in_hand).then(|| turned_over(tile, item.upright_in_hand))
    });
    match flipped {
        Some(tile) => Some((extruded(&tile)?, false)),
        None => self::item(content, tiles, item),
    }
}

/// A tile (sRGB RGBA8, `TILE_SIZE` square) turned over along the line that
/// stands up in hand, which stays where it is: what was on its left is on
/// its right. The line is the diagonal from the bottom left to the top
/// right, or for an `upright` item the one up the middle.
fn turned_over(tile: &[u8], upright: bool) -> Vec<u8> {
    let size = TILE_SIZE as usize;
    let mut turned = vec![0; size * size * 4];
    for (i, texel) in turned.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % size, i / size);
        let (column, row) = match upright {
            true => (size - 1 - x, y),
            false => (size - 1 - y, size - 1 - x),
        };
        let from = (row * size + column) * 4;
        if let Some(source) = tile.get(from..from + 4) {
            texel.copy_from_slice(source);
        }
    }
    turned
}

/// Where an item is held on its tile: by the end of it nearest the bottom
/// left corner, where a tool's handle is drawn, or by its bottom if it
/// stands upright.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Handle {
    /// Whether it stands as it's drawn; otherwise the diagonal rising from
    /// the corner stands up.
    pub upright: bool,
    /// Whether it lies on the hand: it's upright, and too wide at the
    /// bottom to close a hand round.
    pub rests: bool,
    /// How far from the corner it ends, in pixels both ways, or from the
    /// tile's bottom.
    pub end: f32,
    /// How far on from there the item goes, measured the same.
    pub length: f32,
    /// How far the handle's middle is to the right of the diagonal, and as
    /// far below it, in pixels, or to the right of the tile's middle.
    pub aside: f32,
}

/// The furthest [`Handle::aside`] goes, for an item held by its corner and
/// for an upright one: further would reach out of the body.
pub const MOST_ASIDE: f32 = 0.75;
pub const MOST_ASIDE_UPRIGHT: f32 = 2.5;

/// How wide an upright item's bottom can be and still be held in the fist,
/// in pixels.
const WIDEST_HELD: usize = 6;

/// How much of a handle, from its end, says where its middle is, in lines
/// across it half a pixel apart: as much as a hand covers.
const HANDLE_LINES: usize = 4;

/// Where an item is held by what's drawn on its tile (sRGB RGBA8,
/// `TILE_SIZE` square).
pub fn handle(tile: &[u8], upright: bool) -> Handle {
    let size = TILE_SIZE as usize;
    let texels = tile.as_chunks::<4>().0.iter().enumerate();
    let solid = texels.filter(|(_, texel)| opaque(texel[3]));
    let from_corner = solid.map(|(i, _)| (i % size, size - 1 - i / size));
    // Lines across the handle, two to a pixel.
    let line = |(x, y): (usize, usize)| if upright { 2 * y } else { x + y };
    let lines = from_corner.clone().map(line);
    let (Some(nearest), Some(furthest)) = (lines.clone().min(), lines.max()) else {
        return Handle {
            upright,
            ..default()
        };
    };
    let held = from_corner.filter(|&at| line(at) < nearest + HANDLE_LINES);
    let aside = |(x, y): (usize, usize)| match upright {
        true => x as f32 - (size - 1) as f32 / 2.0,
        false => (x as f32 - y as f32) / 2.0,
    };
    let across = held.clone().map(|(x, _)| x);
    let width = across.clone().max().unwrap_or(0) - across.min().unwrap_or(0) + 1;
    let (count, sum) = held.fold((0.0, 0.0), |(count, sum), at| {
        (count + 1.0, sum + aside(at))
    });
    let most = match upright {
        true => MOST_ASIDE_UPRIGHT,
        false => MOST_ASIDE,
    };
    Handle {
        upright,
        rests: upright && width > WIDEST_HELD,
        end: nearest as f32 / 2.0,
        length: (furthest - nearest) as f32 / 2.0 + 1.0,
        aside: (sum / count).clamp(-most, most),
    }
}

/// Collects triangles' corners.
#[derive(Default)]
struct Builder {
    /// A quarter turn about Y exchanges the two side shades.
    sideways: bool,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Builder {
    /// A flat polygon (a fan from its first corner), wound counter-clockwise
    /// seen from the side `normal` points to.
    fn polygon(&mut self, corners: &[(Vec3, Vec2)], normal: Vec3) {
        if corners.len() < 3 {
            return;
        }
        let first = self.positions.len() as u32;
        let brightness = shade(if self.sideways { normal.zyx() } else { normal });
        for &(pos, uv) in corners {
            self.positions.push(pos.to_array());
            self.normals.push(normal.to_array());
            self.uvs.push(uv.to_array());
            self.colors.push([brightness, brightness, brightness, 1.0]);
        }
        // Wound the way the normal says, whichever way the corners go.
        let a = Vec3::from(self.positions[first as usize]);
        let b = Vec3::from(self.positions[first as usize + 1]);
        let c = Vec3::from(self.positions[first as usize + 2]);
        let flip = (b - a).cross(c - a).dot(normal) < 0.0;
        for i in 1..corners.len() as u32 - 1 {
            if flip {
                self.indices.extend([first, first + i + 1, first + i]);
            } else {
                self.indices.extend([first, first + i, first + i + 1]);
            }
        }
    }

    fn mesh(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(Indices::U32(self.indices))
    }
}

/// How far into a tile of the atlas its uvs are kept, so nearest sampling
/// at a tile's edge never reads its neighbour's.
const INSET: f32 = 1e-3;

/// A block's model, from its `faces` (block coordinates, 0 to 1), centred
/// on the origin, a block across, textured from an atlas of the `tiles`
/// its faces' layers name. `None` if no face has a tile.
pub fn block(faces: &[BakedFace], tiles: &[Vec<u8>]) -> Option<Textured> {
    let mut layers: Vec<u32> = Vec::new();
    for face in faces {
        if tiles.get(face.layer as usize).is_some() && !layers.contains(&face.layer) {
            layers.push(face.layer);
        }
    }
    if layers.is_empty() {
        return None;
    }
    let count = layers.len() as f32;
    let mut builder = Builder::default();
    for face in faces {
        let Some(slot) = layers.iter().position(|&layer| layer == face.layer) else {
            continue;
        };
        let corners: Vec<(Vec3, Vec2)> = face
            .vertices
            .iter()
            .map(|v| {
                let uv = v.uv.clamp(Vec2::splat(INSET), Vec2::splat(1.0 - INSET));
                (
                    v.pos - Vec3::splat(0.5),
                    Vec2::new((slot as f32 + uv.x) / count, uv.y),
                )
            })
            .collect();
        builder.polygon(&corners, face.normal);
    }
    let tile = TILE_SIZE as usize;
    let width = tile * layers.len();
    let mut pixels = vec![0; width * tile * 4];
    for (slot, &layer) in layers.iter().enumerate() {
        let source = &tiles[layer as usize];
        for row in 0..tile {
            let from = row * tile * 4;
            let to = (row * width + slot * tile) * 4;
            if let Some(line) = source.get(from..from + tile * 4) {
                pixels[to..to + tile * 4].copy_from_slice(line);
            }
        }
    }
    Some(Textured {
        mesh: builder.mesh(),
        width: width as u32,
        height: TILE_SIZE,
        pixels,
    })
}

/// Whether a texel (sRGB RGBA8) is solid enough to draw.
fn opaque(alpha: u8) -> bool {
    alpha >= 128
}

/// A tile (sRGB RGBA8, `TILE_SIZE` square) extruded a pixel deep: a block
/// across, centred on the origin, facing +Z, its top up. `None` if no
/// pixel of it is opaque.
pub fn extruded(tile: &[u8]) -> Option<Textured> {
    extrude(tile, |p| p, false)
}

/// Lay the tile face up before shading it. Swap axes exactly so the
/// bottom rests on the floor. The entity supplies the actual yaw.
pub(crate) fn lying(tile: &[u8], sideways: bool) -> Option<Textured> {
    extrude(tile, |p| Vec3::new(p.x, p.z, -p.y), sideways)
}

fn extrude(tile: &[u8], orient: impl Fn(Vec3) -> Vec3, sideways: bool) -> Option<Textured> {
    let size = TILE_SIZE as i32;
    let alpha = |x: i32, y: i32| -> u8 {
        if x < 0 || y < 0 || x >= size || y >= size {
            return 0;
        }
        tile.get(((y * size + x) * 4 + 3) as usize)
            .copied()
            .unwrap_or(0)
    };
    let pixel = 1.0 / size as f32;
    let half = pixel / 2.0;
    let mut builder = Builder {
        sideways,
        ..default()
    };
    let mut any = false;
    // Texel (x, y) spans x/16 - 0.5 to (x+1)/16 - 0.5 across, and from
    // 0.5 - y/16 down to 0.5 - (y+1)/16 (rows go down).
    let corner = |x: f32, y: f32, z: f32| orient(Vec3::new(x * pixel - 0.5, 0.5 - y * pixel, z));
    let uv = |x: f32, y: f32| Vec2::new(x * pixel, y * pixel);
    for y in 0..size {
        for x in 0..size {
            if !opaque(alpha(x, y)) {
                continue;
            }
            any = true;
            let (fx, fy) = (x as f32, y as f32);
            // The middle of the texel, so its edges take its colour.
            let middle = uv(fx + 0.5, fy + 0.5);
            let edges = [
                // Left, right, up and down: the neighbour, and the edge's
                // corners (x, y) on the tile.
                (IVec2::new(-1, 0), Vec3::NEG_X, [(fx, fy), (fx, fy + 1.0)]),
                (
                    IVec2::new(1, 0),
                    Vec3::X,
                    [(fx + 1.0, fy), (fx + 1.0, fy + 1.0)],
                ),
                (IVec2::new(0, -1), Vec3::Y, [(fx, fy), (fx + 1.0, fy)]),
                (
                    IVec2::new(0, 1),
                    Vec3::NEG_Y,
                    [(fx, fy + 1.0), (fx + 1.0, fy + 1.0)],
                ),
            ];
            for (step, normal, [(ax, ay), (bx, by)]) in edges {
                if opaque(alpha(x + step.x, y + step.y)) {
                    continue;
                }
                builder.polygon(
                    &[
                        (corner(ax, ay, half), middle),
                        (corner(bx, by, half), middle),
                        (corner(bx, by, -half), middle),
                        (corner(ax, ay, -half), middle),
                    ],
                    orient(normal),
                );
            }
            // Its own square, front and back. One of the whole tile, its
            // clear texels cut away, wouldn't quite meet the edges.
            for (z, normal) in [(half, Vec3::Z), (-half, Vec3::NEG_Z)] {
                builder.polygon(
                    &[
                        (corner(fx, fy, z), middle),
                        (corner(fx + 1.0, fy, z), middle),
                        (corner(fx + 1.0, fy + 1.0, z), middle),
                        (corner(fx, fy + 1.0, z), middle),
                    ],
                    orient(normal),
                );
            }
        }
    }
    if !any {
        return None;
    }
    Some(Textured {
        mesh: builder.mesh(),
        width: TILE_SIZE,
        height: TILE_SIZE,
        pixels: tile.to_vec(),
    })
}

/// A hand's `boxes`, `scale` blocks to each of their pixels, shaded face
/// by face in their own colours, with no texture worth sampling (every uv
/// is 0).
pub fn boxes(boxes: &[HandBox], scale: f32) -> Mesh {
    let mut builder = Builder::default();
    for piece in boxes {
        let (from, to) = (Vec3::from(piece.from), Vec3::from(piece.to));
        let (middle, h) = ((from + to) / 2.0 * scale, (to - from) / 2.0 * scale);
        let first = builder.colors.len();
        for normal in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
        ] {
            // Two axes across the face.
            let (u, v) = normal.any_orthonormal_pair();
            let corners: Vec<(Vec3, Vec2)> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .into_iter()
                .map(|(a, b): (f32, f32)| (middle + (normal + u * a + v * b) * h, Vec2::ZERO))
                .collect();
            builder.polygon(&corners, normal);
        }
        let color = piece.color().to_linear();
        for shaded in &mut builder.colors[first..] {
            shaded[0] *= color.red;
            shaded[1] *= color.green;
            shaded[2] *= color.blue;
        }
    }
    builder.mesh()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;
    use defaria_core::content::{block as fixture_block, fixture};

    fn positions(mesh: &Mesh) -> Vec<Vec3> {
        match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(p)) => p.iter().map(|&p| p.into()).collect(),
            _ => panic!("no positions"),
        }
    }

    fn triangles(mesh: &Mesh) -> Vec<[Vec3; 3]> {
        let p = positions(mesh);
        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!("no indices")
        };
        indices
            .chunks(3)
            .map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]])
            .collect()
    }

    /// Every triangle faces the way its normal says (counter-clockwise
    /// seen from outside).
    fn faces_outward(mesh: &Mesh) {
        let Some(VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("no normals")
        };
        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!()
        };
        for (t, i) in triangles(mesh).iter().zip(indices.chunks(3)) {
            let normal = Vec3::from(normals[i[0] as usize]);
            let facing = (t[1] - t[0]).cross(t[2] - t[0]);
            assert!(facing.dot(normal) > 0.0, "{t:?} against {normal}");
        }
    }

    fn solid_tiles(count: usize) -> Vec<Vec<u8>> {
        (0..count)
            .map(|i| [i as u8, 0, 0, 255].repeat((TILE_SIZE * TILE_SIZE) as usize))
            .collect()
    }

    /// A full block: six faces of two triangles, a block across, centred,
    /// facing outward, its atlas a tile per layer its faces use.
    #[test]
    fn a_block_is_its_model_centred() {
        let content = fixture();
        let stone = content.state(fixture_block("stone"));
        let tiles = solid_tiles(content.textures.len());
        let built = block(&stone.faces, &tiles).unwrap();
        assert_eq!(triangles(&built.mesh).len(), 12);
        let points = positions(&built.mesh);
        let min = points.iter().fold(Vec3::MAX, |a, &b| a.min(b));
        let max = points.iter().fold(Vec3::MIN, |a, &b| a.max(b));
        assert_eq!((min, max), (Vec3::splat(-0.5), Vec3::splat(0.5)));
        faces_outward(&built.mesh);
        let mut layers: Vec<u32> = stone.faces.iter().map(|f| f.layer).collect();
        layers.sort();
        layers.dedup();
        assert_eq!(built.width, TILE_SIZE * layers.len() as u32);
        assert_eq!(built.pixels.len() as u32, built.width * built.height * 4);
    }

    /// A translucent block blends, an opaque or cut-out one is cut out by
    /// its texture, and so is an item with a texture of its own.
    #[test]
    fn a_translucent_block_is_see_through() {
        let content = fixture();
        let mode = |id: &str| alpha_mode(content, content.default_item(id).unwrap());
        assert_eq!(mode("fixture:glass"), AlphaMode::Blend);
        for id in ["fixture:stone", "fixture:leaves", "fixture:pickaxe"] {
            assert_eq!(mode(id), AlphaMode::Mask(0.5), "{id}");
        }
    }

    /// A slab is half a block high.
    #[test]
    fn a_slab_is_half_height() {
        let content = fixture();
        let slab = fixture_block("slab(stone)");
        let tiles = solid_tiles(content.textures.len());
        let built = block(&content.state(slab).faces, &tiles).unwrap();
        let top = positions(&built.mesh)
            .iter()
            .fold(f32::MIN, |a, p| a.max(p.y));
        assert_eq!(top, 0.0);
    }

    /// No tiles, nothing to draw.
    #[test]
    fn a_block_without_tiles_is_none() {
        let content = fixture();
        let stone = content.state(fixture_block("stone"));
        assert!(block(&stone.faces, &[]).is_none());
    }

    /// A tile with one opaque pixel: its front and back (the whole tile,
    /// cut out by the texture) and four edges a pixel long, facing out.
    #[test]
    fn one_pixel_extrudes_into_a_little_box() {
        let mut tile = vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize];
        let (x, y) = (3, 5);
        tile[((y * TILE_SIZE + x) * 4 + 3) as usize] = 255;
        let built = extruded(&tile).unwrap();
        assert_eq!(triangles(&built.mesh).len(), (4 + 2) * 2);
        faces_outward(&built.mesh);
        // All of it is around that pixel: x from 3/16 to 4/16 across.
        let pixel = 1.0 / 16.0;
        for p in &positions(&built.mesh) {
            assert!(p.x >= 3.0 * pixel - 0.5 - 1e-6 && p.x <= 4.0 * pixel - 0.5 + 1e-6);
            assert!(p.z.abs() <= pixel / 2.0 + 1e-6);
        }
    }

    /// Two opaque pixels side by side share no edge between them.
    #[test]
    fn neighbouring_pixels_share_no_inner_edge() {
        let mut tile = vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize];
        for x in [3, 4] {
            tile[((5 * TILE_SIZE + x) * 4 + 3) as usize] = 255;
        }
        let built = extruded(&tile).unwrap();
        // Six edges (two long sides of two each, two ends), and each one's
        // front and back.
        assert_eq!(triangles(&built.mesh).len(), (6 + 4) * 2);
    }

    /// An extruded tile is closed: every side of its triangles is another's
    /// too, corner for corner, so there's no crack to see through.
    #[test]
    fn an_extruded_tile_has_no_cracks() {
        let mut tile = vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize];
        // A ring, with a pixel off its corner.
        for (x, y) in [
            (0, 0),
            (1, 0),
            (2, 0),
            (0, 1),
            (2, 1),
            (0, 2),
            (1, 2),
            (2, 2),
            (3, 3),
        ] {
            tile[((y * TILE_SIZE + x) * 4 + 3) as usize] = 255;
        }
        let built = extruded(&tile).unwrap();
        faces_outward(&built.mesh);
        let mut sides = std::collections::HashMap::new();
        for [a, b, c] in triangles(&built.mesh) {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                let key = |p: Vec3| p.to_array().map(f32::to_bits);
                *sides.entry((key(from), key(to))).or_insert(0) += 1;
            }
        }
        for (&(from, to), count) in &sides {
            assert_eq!(sides.get(&(to, from)), Some(count));
        }
    }

    /// Turned over, a tile keeps its rising diagonal and swaps the sides of
    /// it, or an upright one the sides of its middle; twice, it's as it was.
    #[test]
    fn turning_a_tile_over_swaps_the_sides_of_its_diagonal() {
        let size = TILE_SIZE as usize;
        let tile: Vec<u8> = (0..size * size)
            .flat_map(|i| [(i % size) as u8, (i / size) as u8, 0, 255])
            .collect();
        let turned = turned_over(&tile, false);
        // What's drawn at (x, y), rows going down, was drawn where.
        let was = |x: usize, y: usize| {
            let at = (y * size + x) * 4;
            [turned[at], turned[at + 1]]
        };
        assert_eq!(was(0, 15), [0, 15], "the bottom left");
        assert_eq!(was(15, 0), [15, 0], "the top right");
        assert_eq!(was(6, 9), [6, 9], "on the diagonal");
        assert_eq!(was(15, 15), [0, 0], "the top left to the bottom right");
        assert_eq!(was(12, 5), [10, 3]);
        assert_eq!(turned_over(&turned, false), tile);
        // An upright one turns over left to right.
        let turned = turned_over(&tile, true);
        let at = (5 * size + 12) * 4;
        assert_eq!(turned[at..at + 2], [3, 5]);
        assert_eq!(turned_over(&turned, true), tile);
    }

    /// The hand holds the axe with its blade, which is drawn on the left of
    /// the handle, to the right, the hand's front. It lies in the world as
    /// it's drawn, and an item that isn't turned over is held as it's drawn.
    #[test]
    fn an_axe_is_held_blade_first() {
        let content = fixture();
        let tiles = crate::block_texture::tests::tiles_on_disk(content);
        // How many more of its pixels are right of the rising diagonal
        // than left of it.
        let leans = |(built, _): (Textured, bool)| {
            let size = TILE_SIZE as usize;
            let solid = built.pixels.as_chunks::<4>().0.iter().enumerate();
            solid
                .filter(|(_, texel)| opaque(texel[3]))
                .map(|(i, _)| ((i % size + i / size) as i32 - (size as i32 - 1)).signum())
                .sum::<i32>()
        };
        let axe = content.default_item("fixture:axe").unwrap();
        assert!(leans(item(content, &tiles, axe).unwrap()) < -5);
        assert!(leans(in_hand(content, &tiles, axe).unwrap()) > 5);
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let [held, lying] =
            [in_hand, item].map(|draw| draw(content, &tiles, pickaxe).unwrap().0.pixels);
        assert!(held == lying);
    }

    /// A clear tile extrudes into nothing.
    #[test]
    fn a_clear_tile_is_none() {
        assert!(extruded(&vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize]).is_none());
    }

    /// A hand's boxes: each its size, facing outward, in its own colour,
    /// darker underneath than on top.
    #[test]
    fn a_hands_boxes_are_built() {
        let piece = |from, to, color: &str| HandBox {
            from,
            to,
            color: color.into(),
        };
        let mesh = boxes(
            &[
                piece([-1.0, 0.0, 0.0], [1.0, 2.0, 3.0], "#ff0000"),
                piece([1.0, 0.0, 0.0], [2.0, 1.0, 8.0], "#0000ff"),
            ],
            0.5,
        );
        assert_eq!(triangles(&mesh).len(), 24);
        faces_outward(&mesh);
        let points = positions(&mesh);
        let ends = |points: &[Vec3]| {
            let least = points.iter().fold(Vec3::MAX, |a, &b| a.min(b));
            (least, points.iter().fold(Vec3::MIN, |a, &b| a.max(b)))
        };
        let first = ends(&points[..24]);
        assert_eq!(first, (Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 1.0, 1.5)));
        assert_eq!(ends(&points[24..]).1, Vec3::new(1.0, 0.5, 4.0));
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("no colors")
        };
        let brightest = |y: f32| {
            let there = points[..24].iter().zip(colors).filter(|(p, _)| p.y == y);
            there.map(|(_, color)| color[0]).fold(0.0, f32::max)
        };
        assert_eq!(brightest(1.0), 1.0, "the top");
        let bottom = &colors[12..16];
        assert_eq!(bottom, [[0.5, 0.0, 0.0, 1.0]; 4], "underneath");
        assert!(colors[24..].iter().all(|c| c[0] == 0.0 && c[2] > 0.0));
    }

    /// A handle is what's drawn nearest the tile's bottom left corner: how
    /// far in it ends, how long the item is, and how far off the diagonal
    /// the handle's middle is.
    #[test]
    fn a_handle_is_nearest_the_corner() {
        let handle_of = |upright: bool, solid: &[(u32, u32)]| {
            let mut tile = vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize];
            for (x, y) in solid {
                tile[((y * TILE_SIZE + x) * 4 + 3) as usize] = 255;
            }
            let handle = handle(&tile, upright);
            assert_eq!(handle.upright, upright);
            (handle.end, handle.length, handle.aside)
        };
        let handle = |solid| handle_of(false, solid);
        assert_eq!(handle(&[(0, 15), (8, 7)]), (0.0, 9.0, 0.0));
        // The head, far from the end, doesn't count.
        assert_eq!(handle(&[(2, 13), (3, 12), (12, 7)]), (2.0, 9.0, 0.0));
        assert_eq!(handle(&[(2, 12), (3, 11), (12, 7)]), (2.5, 8.5, -0.5));
        assert_eq!(handle(&[(3, 14), (8, 7)]), (2.0, 7.0, 0.75));
        assert_eq!(handle(&[(0, 5)]), (5.0, 1.0, -0.75));
        assert_eq!(handle(&[]), (0.0, 0.0, 0.0));
        // Upright, it's the bottom of what's drawn.
        let upright = |solid| handle_of(true, solid);
        assert_eq!(upright(&[(7, 14), (8, 13), (2, 5)]), (1.0, 10.0, 0.0));
        assert_eq!(upright(&[(5, 15), (15, 9)]), (0.0, 7.0, -2.5));
        assert_eq!(upright(&[(15, 15)]), (0.0, 1.0, 2.5));
        assert_eq!(upright(&[]), (0.0, 0.0, 0.0));
    }

    /// An upright item lies on the hand if it's too wide to hold where it
    /// would be held.
    #[test]
    fn a_wide_item_rests_on_the_hand() {
        let rests = |upright: bool, solid: &[(u32, u32)]| {
            let mut tile = vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize];
            for (x, y) in solid {
                tile[((y * TILE_SIZE + x) * 4 + 3) as usize] = 255;
            }
            handle(&tile, upright).rests
        };
        let (stem, wide) = ([(5, 15), (10, 14)], [(4, 15), (10, 14)]);
        assert_eq!(
            [&stem, &wide].map(|solid| rests(true, solid)),
            [false, true]
        );
        // Wide only above the hand.
        assert!(!rests(true, &[(7, 15), (0, 12), (15, 12)]));
        assert!(!rests(false, &wide));
    }
}
