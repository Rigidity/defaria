//! Drawing item icons on the CPU from the block texture's tiles.
//!
//! A block's icon is its default state's baked model drawn in isometric
//! view from above the south-east corner, so the top, south and east faces
//! show, each shaded by a fixed amount (top brightest) the way the world's
//! sun would. Faces are drawn into a depth buffer with nearest-texel
//! sampling, [`SUPERSAMPLE`]² samples a pixel, so any model works, slabs
//! and other partial shapes included. A translucent block's (glass, water)
//! blend, so what's behind the icon shows through it as the world does
//! through the block. An item with its own texture shows that tile, flat.
//!
//! Every function here is plain data in, pixels out: sRGB RGBA8, rows top
//! first.

use std::sync::LazyLock;

use bevy::prelude::*;

use crate::block_texture::TILE_SIZE;
use defaria_core::content::{BakedFace, Content, ItemStateInfo, Render};

/// Width and height of a block icon, in pixels: at least the icon's size
/// on a scale-2 (retina) window, so it's only ever scaled down.
pub const BLOCK_ICON_SIZE: u32 = 128;
/// Samples per pixel along each axis, averaged, to smooth the edges.
const SUPERSAMPLE: u32 = 2;
/// The share of the icon's height the whole cube takes up.
const FILL: f32 = 0.94;

/// What an icon shows.
#[derive(Debug, Clone, PartialEq)]
pub struct IconPixels {
    pub size: u32,
    /// sRGB RGBA8, rows top first.
    pub data: Vec<u8>,
    /// Whether it's a flat tile, to be scaled up crisply, rather than a
    /// drawing to be scaled smoothly.
    pub flat: bool,
}

/// The icon for `item`. An item with a texture of its own shows that tile;
/// one that places a block shows the block; anything else (or a tile
/// that isn't there) is fully transparent.
pub fn item_icon(content: &Content, item: &ItemStateInfo, tiles: &[Vec<u8>]) -> IconPixels {
    if let Some(layer) = item.texture {
        if let Some(tile) = tiles.get(layer as usize) {
            return IconPixels {
                size: TILE_SIZE,
                data: tile.clone(),
                flat: true,
            };
        }
    } else if let Some(block) = item.block {
        let state = content.state(block);
        return IconPixels {
            size: BLOCK_ICON_SIZE,
            data: block_icon(&state.faces, state.render, tiles, BLOCK_ICON_SIZE),
            flat: false,
        };
    }
    IconPixels {
        size: TILE_SIZE,
        data: vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize],
        flat: true,
    }
}

/// The direction the icon is seen from, toward the viewer: up, south (+Z)
/// and east (+X) equally.
fn toward_viewer() -> Vec3 {
    Vec3::ONE.normalize()
}

/// Where a point of the block, in block coordinates (a full block is 0 to
/// 1), lands on an icon `size` pixels square: x right, y down, in pixels,
/// and z its nearness to the viewer.
pub fn project(pos: Vec3, size: f32) -> Vec3 {
    let q = pos - Vec3::splat(0.5);
    let right = Vec3::new(1.0, 0.0, -1.0).normalize();
    let up = toward_viewer().cross(right);
    // A cube is `2 * (0.5 + 1 + 0.5) / sqrt(6)` tall from corner to corner.
    let scale = size * FILL / (4.0 / 6f32.sqrt());
    Vec3::new(
        size / 2.0 + q.dot(right) * scale,
        size / 2.0 - q.dot(up) * scale,
        q.dot(toward_viewer()),
    )
}

/// How bright a face pointing along `normal` is drawn: the top fully lit,
/// south a little darker, east darker still, the bottom darkest.
pub fn shade(normal: Vec3) -> f32 {
    let n = normal.normalize_or_zero();
    let vertical = if n.y > 0.0 { 1.0 } else { 0.5 };
    n.x * n.x * 0.62 + n.z * n.z * 0.8 + n.y * n.y * vertical
}

/// Draws `faces` (a block state's baked faces) in isometric view, `size`
/// pixels square, as `render` says. Faces turned away from the viewer are
/// skipped; the rest go through a depth buffer, so any shape draws right,
/// or, translucent, blend over the ones behind them.
pub fn block_icon(faces: &[BakedFace], render: Render, tiles: &[Vec<u8>], size: u32) -> Vec<u8> {
    let linear = &*LINEAR;
    let samples = size * SUPERSAMPLE;
    let count = (samples * samples) as usize;
    let see_through = render == Render::Translucent;
    // Linear, premultiplied RGBA per sample, and nearness.
    let mut color = vec![Vec4::ZERO; count];
    let mut depth = vec![f32::NEG_INFINITY; count];
    // A translucent block's, before they're blended: every sample of every
    // face, where it is and how near.
    let mut layers: Vec<(usize, f32, Vec4)> = Vec::new();
    for face in faces {
        if face.normal.dot(toward_viewer()) <= 1e-4 || face.vertices.len() < 3 {
            continue;
        }
        let Some(tile) = tiles.get(face.layer as usize) else {
            continue;
        };
        let brightness = shade(face.normal);
        let points: Vec<(Vec3, Vec2)> = face
            .vertices
            .iter()
            .map(|v| (project(v.pos, samples as f32), v.uv))
            .collect();
        // A fan of triangles from the first vertex.
        for i in 1..points.len() - 1 {
            let triangle = [points[0], points[i], points[i + 1]];
            fill_triangle(triangle, samples, |index, uv, near| {
                let texel = sample(tile, uv);
                let rgb = Vec3::from_array(std::array::from_fn(|c| linear[texel[c] as usize]));
                let rgb = rgb * brightness;
                if see_through {
                    let alpha = texel[3] as f32 / 255.0;
                    layers.push((index, near, (rgb * alpha).extend(alpha)));
                    return;
                }
                if near < depth[index] - SAME_DEPTH || texel[3] < 128 {
                    return;
                }
                depth[index] = near;
                color[index] = rgb.extend(1.0);
            });
        }
    }
    blend(layers, &mut color);
    downsample(&color, size)
}

/// How near each other two samples are to count as in the same place.
const SAME_DEPTH: f32 = 1e-5;

/// Blends each sample's `layers` (its index, nearness and premultiplied
/// color) over `color`, the farthest first. Those in the same place, along
/// the edge two triangles share, count once.
fn blend(mut layers: Vec<(usize, f32, Vec4)>, color: &mut [Vec4]) {
    layers.sort_by(|a, b| (a.0.cmp(&b.0)).then(a.1.total_cmp(&b.1)));
    layers.dedup_by(|b, a| a.0 == b.0 && b.1 - a.1 < SAME_DEPTH);
    for (index, _, over) in layers {
        color[index] = over + color[index] * (1.0 - over.w);
    }
}

/// Calls `plot(sample index, uv, nearness)` for each sample center inside
/// `triangle` (projected position and uv at each corner), on a square grid
/// `samples` wide.
fn fill_triangle(
    triangle: [(Vec3, Vec2); 3],
    samples: u32,
    mut plot: impl FnMut(usize, Vec2, f32),
) {
    let [(a, ua), (b, ub), (c, uc)] = triangle;
    let edge = |p: Vec2, q: Vec2, r: Vec2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let area = edge(a.xy(), b.xy(), c.xy());
    if area.abs() < 1e-6 {
        return;
    }
    let min = a.xy().min(b.xy()).min(c.xy()).floor().max(Vec2::ZERO);
    let max = a
        .xy()
        .max(b.xy())
        .max(c.xy())
        .ceil()
        .min(Vec2::splat(samples as f32));
    for y in min.y as u32..max.y as u32 {
        for x in min.x as u32..max.x as u32 {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            // Barycentric weights, the same sign as the area inside.
            let wa = edge(b.xy(), c.xy(), p) / area;
            let wb = edge(c.xy(), a.xy(), p) / area;
            let wc = edge(a.xy(), b.xy(), p) / area;
            if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                continue;
            }
            let uv = ua * wa + ub * wb + uc * wc;
            let near = a.z * wa + b.z * wb + c.z * wc;
            plot((y * samples + x) as usize, uv, near);
        }
    }
}

/// The tile's texel at `uv`, nearest, clamped to the tile.
fn sample(tile: &[u8], uv: Vec2) -> [u8; 4] {
    let texel = |t: f32| ((t * TILE_SIZE as f32).floor() as i32).clamp(0, TILE_SIZE as i32 - 1);
    let i = ((texel(uv.y) * TILE_SIZE as i32 + texel(uv.x)) * 4) as usize;
    tile.get(i..i + 4)
        .map_or([0; 4], |t| [t[0], t[1], t[2], t[3]])
}

/// Averages each [`SUPERSAMPLE`]² block of linear premultiplied samples into
/// one sRGB RGBA8 pixel.
fn downsample(color: &[Vec4], size: u32) -> Vec<u8> {
    let samples = size * SUPERSAMPLE;
    let per_pixel = (SUPERSAMPLE * SUPERSAMPLE) as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = Vec4::ZERO;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let index = (y * SUPERSAMPLE + sy) * samples + x * SUPERSAMPLE + sx;
                    sum += color[index as usize];
                }
            }
            let average = sum / per_pixel;
            let alpha = average.w;
            let rgb = if alpha > 0.0 {
                average.xyz() / alpha
            } else {
                Vec3::ZERO
            };
            out.extend([
                to_srgb(rgb.x),
                to_srgb(rgb.y),
                to_srgb(rgb.z),
                (alpha * 255.0).round() as u8,
            ]);
        }
    }
    out
}

/// Decode each possible sRGB byte once instead of raising three channels
/// to a power for every sample of every icon.
static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| std::array::from_fn(|i| to_linear(i as u8)));

fn to_linear(value: u8) -> f32 {
    let c = value as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(value: f32) -> u8 {
    let c = value.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::{BlockState, block, fixture, grass};

    #[test]
    fn linear_table_preserves_every_srgb_byte() {
        for value in 0..=u8::MAX {
            assert_eq!(LINEAR[value as usize].to_bits(), to_linear(value).to_bits());
            assert_eq!(to_srgb(LINEAR[value as usize]), value);
        }
    }

    /// One solid tile per texture: tile `i` is the color `colors(i)`.
    fn solid_tiles(colors: impl Fn(usize) -> [u8; 4]) -> Vec<Vec<u8>> {
        (0..fixture().textures.len())
            .map(|i| colors(i).repeat((TILE_SIZE * TILE_SIZE) as usize))
            .collect()
    }

    fn pixel(data: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    }

    fn icon_of(state: BlockState, tiles: &[Vec<u8>]) -> Vec<u8> {
        let state = fixture().state(state);
        block_icon(&state.faces, state.render, tiles, BLOCK_ICON_SIZE)
    }

    /// Rows of the icon with any opaque pixel in them.
    fn opaque_rows(data: &[u8], size: u32) -> std::ops::RangeInclusive<u32> {
        let rows: Vec<u32> = (0..size)
            .filter(|&y| (0..size).any(|x| pixel(data, size, x, y)[3] == 255))
            .collect();
        rows[0]..=*rows.last().unwrap()
    }

    #[test]
    fn a_cube_shows_its_top_south_and_east_faces_shaded() {
        let white = solid_tiles(|_| [255; 4]);
        let icon = icon_of(block("stone"), &white);
        let s = BLOCK_ICON_SIZE;
        // The top is above the middle, south bottom left, east bottom right.
        let top = pixel(&icon, s, s / 2, s / 4);
        let south = pixel(&icon, s, s / 4, s * 5 / 8);
        let east = pixel(&icon, s, s * 3 / 4, s * 5 / 8);
        assert_eq!(top, [255; 4]);
        assert_eq!(south[..3], [to_srgb(0.8); 3]);
        assert_eq!(south[3], 255);
        assert_eq!(east[..3], [to_srgb(0.62); 3]);
        assert_eq!(east[3], 255);
        // Corners are outside the hexagon.
        assert_eq!(pixel(&icon, s, 0, 0)[3], 0);
        assert_eq!(pixel(&icon, s, s - 1, s - 1)[3], 0);
        // It fills most of the icon's height.
        let rows = opaque_rows(&icon, s);
        assert!(rows.end() - rows.start() + 1 >= s * 9 / 10, "{rows:?}");
    }

    /// The faces show their own textures: grass has a different top.
    #[test]
    fn each_face_shows_its_texture() {
        let content = fixture();
        let top = content.texture("fixture:turf(turf=fixture:grass)").unwrap() as usize;
        let tiles = solid_tiles(|i| {
            if i == top {
                [0, 255, 0, 255]
            } else {
                [255, 0, 0, 255]
            }
        });
        let icon = icon_of(grass(), &tiles);
        let s = BLOCK_ICON_SIZE;
        let top = pixel(&icon, s, s / 2, s / 4);
        let side = pixel(&icon, s, s / 4, s * 5 / 8);
        assert!(top[1] == 255 && top[0] == 0, "{top:?}");
        assert!(side[0] > 0 && side[1] == 0, "{side:?}");
    }

    /// A slab is drawn half as tall as a full block, and sits at the bottom.
    #[test]
    fn a_slab_is_half_height() {
        let white = solid_tiles(|_| [255; 4]);
        let s = BLOCK_ICON_SIZE;
        let cube = opaque_rows(&icon_of(block("stone"), &white), s);
        let slab = opaque_rows(&icon_of(block("slab(stone)"), &white), s);
        assert_eq!(slab.end(), cube.end());
        let (cube_h, slab_h) = (
            (cube.end() - cube.start()) as f32,
            (slab.end() - slab.start()) as f32,
        );
        // The slab's top face is as deep as the cube's, so it's a bit more
        // than half the height.
        assert!(
            slab_h < cube_h * 0.8 && slab_h > cube_h * 0.5,
            "{slab_h} of {cube_h}"
        );
    }

    /// Where faces overlap, the nearer one shows, whichever is drawn first.
    #[test]
    fn nearer_faces_hide_farther_ones() {
        use defaria_core::content::Vertex;
        // Two upward quads, one above the other, each its own tile.
        let quad = |y: f32, layer: u32| BakedFace {
            vertices: [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]
                .iter()
                .map(|&[x, z]| Vertex {
                    pos: Vec3::new(x, y, z),
                    uv: Vec2::new(x, z),
                })
                .collect(),
            normal: Vec3::Y,
            layer,
            cull: None,
            glow: 0,
        };
        let tiles = vec![
            [255, 0, 0, 255].repeat((TILE_SIZE * TILE_SIZE) as usize),
            [0, 0, 255, 255].repeat((TILE_SIZE * TILE_SIZE) as usize),
        ];
        let s = BLOCK_ICON_SIZE;
        for faces in [[quad(0.2, 0), quad(0.8, 1)], [quad(0.8, 1), quad(0.2, 0)]] {
            let icon = block_icon(&faces, Render::Opaque, &tiles, s);
            // The middle of the icon is covered by both; blue is nearer.
            assert_eq!(pixel(&icon, s, s / 2, s / 2)[..3], [0, 0, 255]);
        }
    }

    /// A translucent block's icon is as see-through as its texture, evenly
    /// over each face; an opaque or cut-out block's is solid.
    #[test]
    fn a_translucent_block_shows_whats_behind_its_icon() {
        let half = solid_tiles(|_| [255, 255, 255, 128]);
        let s = BLOCK_ICON_SIZE;
        // The top, south and east faces, each at two places.
        let spots = [(2, 2), (2, 1), (1, 4), (1, 5), (3, 4), (3, 5)];
        let alphas = |name: &str| {
            let icon = icon_of(block(name), &half);
            spots.map(|(x, y)| pixel(&icon, s, x * s / 4, y * s / 8)[3])
        };
        assert_eq!(alphas("glass"), [128; 6]);
        assert_eq!(alphas("water"), [128; 6]);
        assert_eq!(alphas("stone"), [255; 6]);
        assert_eq!(alphas("leaves"), [255; 6]);
        // Every pixel well inside a face is the same: no line where its two
        // triangles meet, nor between faces.
        let icon = icon_of(block("glass"), &half);
        for y in s / 4..s * 3 / 4 {
            for x in s / 4..s * 3 / 4 {
                assert_eq!(pixel(&icon, s, x, y)[3], 128, "at {x}, {y}");
            }
        }
    }

    /// Where translucent faces overlap, the nearer blends over the farther,
    /// whichever is drawn first; a clear texel shows what's behind it.
    #[test]
    fn translucent_faces_blend_back_to_front() {
        let red = Vec4::new(0.5, 0.0, 0.0, 0.5);
        let blue = Vec4::new(0.0, 0.0, 0.5, 0.5);
        for layers in [
            vec![(0, 0.1, red), (0, 0.4, blue), (1, 0.2, red)],
            vec![(1, 0.2, red), (0, 0.4, blue), (0, 0.1, red)],
        ] {
            let mut color = [Vec4::ZERO; 3];
            blend(layers, &mut color);
            assert_eq!(color[0], Vec4::new(0.25, 0.0, 0.5, 0.75));
            assert_eq!(color[1..], [red, Vec4::ZERO]);
        }
        let mut color = [Vec4::ZERO];
        blend(vec![(0, 0.1, red), (0, 0.4, Vec4::ZERO)], &mut color);
        assert_eq!(color, [red]);
    }

    #[test]
    fn items_with_a_texture_show_their_tile_flat() {
        let content = fixture();
        let pickaxe = content.default_item_info("fixture:pickaxe").unwrap();
        let layer = pickaxe.texture.unwrap() as usize;
        let tiles = solid_tiles(|i| [i as u8, 1, 2, 255]);
        let icon = item_icon(content, pickaxe, &tiles);
        assert!(icon.flat);
        assert_eq!(icon.size, TILE_SIZE);
        assert_eq!(icon.data, tiles[layer]);

        let stone = content.default_item_info("fixture:stone").unwrap();
        let icon = item_icon(content, stone, &tiles);
        assert!(!icon.flat);
        assert_eq!(icon.size, BLOCK_ICON_SIZE);
    }

    /// Before the tiles are built there's nothing to draw, and nothing
    /// panics.
    #[test]
    fn missing_tiles_draw_nothing() {
        let content = fixture();
        for item in &content.item_states {
            let icon = item_icon(content, item, &[]);
            assert!(icon.data.chunks(4).all(|p| p[3] == 0), "{}", item.name);
        }
    }
}
