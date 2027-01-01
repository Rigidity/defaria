//! The pieces a connected texture's faces are drawn from (see
//! `defaria_core::content::Connect`): besides the texture's own tile (the
//! `Piece::Outer` look), four more, each a whole tile, in `Piece`
//! order from `Piece::Horizontal`. The shader takes each quarter of a
//! face from the same quarter of the piece the mesher chose for it.

use bevy::prelude::*;

use super::{TILE_SIZE, layer};
use defaria_core::content::{ConnectPieces, Texture};

/// How many pieces a connected texture has besides its own tile.
pub const OTHER_PIECES: usize = 4;

/// The four other pieces of `texture`, if it connects, each
/// [`TILE_SIZE`]-square sRGB RGBA8 pixels; `tile` is its own. Made from
/// its `connect` layers, or from `tile` by its border.
pub fn pieces<'a>(
    texture: &Texture,
    tile: &[u8],
    image: impl Fn(&str) -> Option<&'a Image>,
) -> Option<Result<Vec<Vec<u8>>, String>> {
    let connect = texture.connect.as_ref()?;
    Some(match &connect.pieces {
        ConnectPieces::Border(border) => Ok(from_border(tile, *border)),
        ConnectPieces::Layers(layers) => from_layers(layers, image),
    })
}

/// Stacks the pieces' layers: each image a strip of the four pieces, or a
/// single tile used in all four.
fn from_layers<'a>(
    layers: &[defaria_core::content::TextureLayer],
    image: impl Fn(&str) -> Option<&'a Image>,
) -> Result<Vec<Vec<u8>>, String> {
    let tile = (TILE_SIZE * TILE_SIZE) as usize;
    let colors = layers
        .iter()
        .map(|layer| {
            let path = &layer.image;
            let image = image(path).ok_or_else(|| format!("{path} isn't loaded"))?;
            let colors =
                layer::colorize(image, &layer.palette).map_err(|error| format!("{path} {error}"))?;
            let count = colors.len() / tile;
            if count != 1 && count != OTHER_PIECES {
                return Err(format!(
                    "{path} has {count} pieces: a piece layer's image is one tile or a strip of {OTHER_PIECES}"
                ));
            }
            Ok(colors)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((0..OTHER_PIECES)
        .map(|piece| {
            let frames: Vec<&[LinearRgba]> = colors
                .iter()
                .map(|colors| {
                    let at = piece % (colors.len() / tile) * tile;
                    &colors[at..at + tile]
                })
                .collect();
            layer::stack(&frames)
        })
        .collect())
}

/// The four pieces made from a framed `tile`: its outer `border` pixels
/// are the frame, and where a piece joins along an edge, the frame there
/// is covered by the pixels just inside it, stretched out to the edge.
/// The inner corner keeps only the frame's corners.
pub fn from_border(tile: &[u8], border: u32) -> Vec<Vec<u8>> {
    let last = TILE_SIZE - 1;
    let inside = |at: u32| at.clamp(border, last - border);
    let in_frame = |at: u32| at < border || at > last - border;
    let pixel = |x: u32, y: u32| {
        let at = ((y * TILE_SIZE + x) * 4) as usize;
        &tile[at..at + 4]
    };
    let piece = |pick: &dyn Fn(u32, u32) -> (u32, u32)| -> Vec<u8> {
        (0..TILE_SIZE)
            .flat_map(|y| (0..TILE_SIZE).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let (x, y) = pick(x, y);
                pixel(x, y).to_vec()
            })
            .collect()
    };
    // In `Piece` order from `Piece::Horizontal`.
    vec![
        // Joined left and right: the frame only above and below.
        piece(&|x, y| (inside(x), y)),
        // Joined above and below: the frame only at the sides.
        piece(&|x, y| (x, inside(y))),
        // The inner corner: only the frame's corners.
        piece(&|x, y| {
            if in_frame(x) && in_frame(y) {
                (x, y)
            } else {
                (inside(x), inside(y))
            }
        }),
        // The middle: no frame.
        piece(&|x, y| (inside(x), inside(y))),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_texture::layer::test_images::{flat_gray, strip};
    use defaria_core::content::{Connect, TextureLayer, palette::Palette};

    /// A tile with a one-pixel frame: red along the top and left, blue
    /// along the bottom and right, green inside.
    fn framed() -> Vec<u8> {
        (0..TILE_SIZE)
            .flat_map(|y| (0..TILE_SIZE).map(move |x| (x, y)))
            .flat_map(|(x, y)| match (x, y) {
                (_, 0) | (0, _) => [255, 0, 0, 255],
                (_, 15) | (15, _) => [0, 0, 255, 255],
                _ => [0, 255, 0, 255],
            })
            .collect()
    }

    fn at(tile: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * TILE_SIZE + x) * 4) as usize;
        tile[i..i + 4].try_into().unwrap()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// Each piece keeps the frame only along the edges it doesn't join.
    #[test]
    fn pieces_from_a_border_keep_the_frame_where_they_dont_join() {
        let [horizontal, vertical, inner, middle]: [Vec<u8>; 4] =
            from_border(&framed(), 1).try_into().unwrap();
        // Joined left and right: framed top and bottom, right to the
        // corners, and not at the sides.
        assert_eq!(at(&horizontal, 0, 0), RED);
        assert_eq!(at(&horizontal, 8, 15), BLUE);
        assert_eq!(at(&horizontal, 0, 8), GREEN);
        assert_eq!(at(&horizontal, 15, 8), GREEN);
        // Joined above and below: framed at the sides only.
        assert_eq!(at(&vertical, 0, 8), RED);
        assert_eq!(at(&vertical, 15, 8), BLUE);
        assert_eq!(at(&vertical, 8, 0), GREEN);
        assert_eq!(at(&vertical, 8, 15), GREEN);
        // The inner corner: only the frame's corner pixels.
        assert_eq!(at(&inner, 0, 0), RED);
        assert_eq!(at(&inner, 15, 15), BLUE);
        assert_eq!(at(&inner, 1, 0), GREEN);
        assert_eq!(at(&inner, 0, 1), GREEN);
        // The middle: no frame at all.
        for (x, y) in [(0, 0), (15, 0), (0, 15), (15, 15), (8, 0), (0, 8)] {
            assert_eq!(at(&middle, x, y), GREEN, "({x}, {y})");
        }
    }

    /// A wider frame is covered all the way across, and the inner corner
    /// keeps all of the frame's corner.
    #[test]
    fn pieces_from_a_wider_border() {
        // A frame two pixels wide: red, green inside.
        let tile: Vec<u8> = (0..TILE_SIZE)
            .flat_map(|y| (0..TILE_SIZE).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                if x < 2 || y < 2 || x > 13 || y > 13 {
                    RED
                } else {
                    GREEN
                }
            })
            .collect();
        let [horizontal, vertical, inner, middle]: [Vec<u8>; 4] =
            from_border(&tile, 2).try_into().unwrap();
        for x in [0, 1, 14, 15] {
            assert_eq!(at(&horizontal, x, 8), GREEN, "x {x}");
            assert_eq!(at(&horizontal, x, 1), RED, "x {x}");
            assert_eq!(at(&middle, x, 1), GREEN, "x {x}");
        }
        for y in [0, 1, 14, 15] {
            assert_eq!(at(&vertical, 8, y), GREEN, "y {y}");
            assert_eq!(at(&vertical, 1, y), RED, "y {y}");
        }
        for (x, y) in [(0, 0), (1, 1), (1, 0), (14, 14), (15, 14)] {
            assert_eq!(at(&inner, x, y), RED, "({x}, {y})");
        }
        for (x, y) in [(2, 0), (0, 2), (2, 1), (8, 0)] {
            assert_eq!(at(&inner, x, y), GREEN, "({x}, {y})");
        }
    }

    /// Piece layers' strips give a piece each, and a single tile shows in
    /// all four; a strip of another length is an error.
    #[test]
    fn pieces_from_layers_take_a_strip_each() {
        let palette = Palette::ramp(&[Srgba::BLACK, Srgba::WHITE]);
        let layers = |images: &[&str]| -> Vec<TextureLayer> {
            images
                .iter()
                .map(|image| TextureLayer {
                    image: image.to_string(),
                    palette,
                })
                .collect()
        };
        let four = strip(&[0, 2, 5, 7]);
        let three = strip(&[0, 2, 5]);
        let still = flat_gray(7);
        let image = |path: &str| match path {
            "four" => Some(&four),
            "three" => Some(&three),
            "still" => Some(&still),
            _ => None,
        };
        let texture = |images: &[&str]| Texture {
            id: "t".into(),
            template: "t".into(),
            layers: layers(&["still"]),
            cutout: false,
            foliage: 0.,
            animation: None,
            connect: Some(Connect {
                pieces: ConnectPieces::Layers(layers(images)),
                with: Vec::new(),
            }),
        };
        let tile = vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize];
        let made = pieces(&texture(&["four"]), &tile, image).unwrap().unwrap();
        assert_eq!(made.len(), OTHER_PIECES);
        let shades: Vec<u8> = made.iter().map(|piece| at(piece, 3, 3)[0]).collect();
        assert!(shades.windows(2).all(|w| w[0] < w[1]), "{shades:?}");
        let same = pieces(&texture(&["still"]), &tile, image).unwrap().unwrap();
        assert!(same.windows(2).all(|w| w[0] == w[1]));
        let error = pieces(&texture(&["three"]), &tile, image)
            .unwrap()
            .unwrap_err();
        assert!(error.contains("3 pieces"), "{error}");
        let mut plain = texture(&["four"]);
        plain.connect = None;
        assert!(pieces(&plain, &tile, image).is_none());
    }
}
