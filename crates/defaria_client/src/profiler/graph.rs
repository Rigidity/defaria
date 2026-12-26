//! The graph of frames' times: the last few seconds from left to right, a
//! column for each stretch of them, as high as the slowest frame in it.

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use crate::ui::UiTheme;
use defaria_core::profile::Frame;

/// How many seconds it shows, and the slowest frames listed are from.
pub const SECONDS: u64 = 30;
/// Its columns, each a logical pixel wide.
pub const COLUMNS: usize = 300;
/// A frame at 60 a second, where it has a line.
pub const SMOOTH: f32 = 1000.0 / 60.0;
/// A frame so slow that it's seen as a hitch.
pub const HITCH: f32 = 2.0 * SMOOTH;

/// How many milliseconds its top may be.
const TOPS: [f32; 8] = [20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0];
/// How many columns the words for it take, which the line keeps clear of.
const WORDS: usize = 64;

/// A stretch's frames: their mean time and the slowest's.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Column {
    pub mean: f32,
    pub worst: f32,
}

/// The [`COLUMNS`] stretches up to `now`, oldest first. A frame is in the
/// one it ended in.
pub fn columns<'a>(frames: impl DoubleEndedIterator<Item = &'a Frame>, now: u64) -> Vec<Column> {
    let wide = SECONDS * 1_000_000_000 / COLUMNS as u64;
    let mut sums = vec![(0u32, 0.0f32, 0.0f32); COLUMNS];
    for frame in frames.rev() {
        let end = frame.at + (f64::from(frame.ms) * 1e6) as u64;
        // The stretches are whole ones since the clock began, so a frame
        // stays in its own as they move along.
        let ago = (now / wide).saturating_sub(end / wide) as usize;
        if ago >= COLUMNS {
            break;
        }
        let (count, sum, worst) = &mut sums[COLUMNS - 1 - ago];
        *count += 1;
        *sum += frame.ms;
        *worst = worst.max(frame.ms);
    }
    (sums.into_iter())
        .map(|(count, sum, worst)| Column {
            mean: sum / count.max(1) as f32,
            worst,
        })
        .collect()
}

/// How many milliseconds the graph's top is, to fit `columns`.
pub fn top(columns: &[Column]) -> f32 {
    let worst = columns.iter().map(|c| c.worst).fold(0.0, f32::max);
    (TOPS.into_iter())
        .find(|&top| top >= worst)
        .unwrap_or(TOPS[TOPS.len() - 1])
}

/// The graph's pixels, `height` high and `top` milliseconds to its top:
/// each column filled to its mean, and in another colour from there to its
/// worst. One with a hitch in it is in the colour for bad from a smooth
/// frame's height up, so it stands out even alone in its column. Heights
/// go by the square root, so that one very slow frame doesn't flatten the
/// rest.
pub fn paint(columns: &[Column], height: usize, top: f32, theme: &UiTheme) -> Vec<u8> {
    let row = |ms: f32| (((ms / top).sqrt() * height as f32).round() as usize).min(height);
    let color = |color: Color| color.to_srgba().to_u8_array();
    let (mean, slower, hitch) = (
        color(theme.progress),
        color(theme.made_first),
        color(theme.missing),
    );
    let line = color(theme.text_dim);
    let smooth = row(SMOOTH);
    let mut pixels = Vec::with_capacity(columns.len() * height * 4);
    for up in (0..height).rev() {
        for (x, column) in columns.iter().enumerate() {
            let hitched = column.worst >= HITCH;
            let usual = if hitched {
                column.mean.min(SMOOTH)
            } else {
                column.mean
            };
            pixels.extend(if up < row(usual) {
                mean
            } else if up < row(column.worst) {
                if hitched { hitch } else { slower }
            } else if up == smooth && x >= WORDS && x % 4 < 2 {
                line
            } else {
                [0; 4]
            });
        }
    }
    pixels
}

pub fn image(height: usize) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: COLUMNS as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0; COLUMNS * height * 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::profile::Area;

    const SECOND: u64 = 1_000_000_000;

    #[test]
    fn a_column_has_its_frames_mean_and_worst() {
        let frame = |at: u64, ms| Frame::told(at, None, &[(Area::Drawing, ms)]);
        let now = 100 * SECOND;
        let frames = [
            frame(69 * SECOND, 90.0),
            frame(80 * SECOND, 90.0),
            frame(95 * SECOND, 4.0),
            frame(95 * SECOND + 4_000_000, 10.0),
            frame(now - 1, 6.0),
        ];
        let columns = columns(frames.iter(), now);
        assert_eq!(columns.len(), COLUMNS);
        let filled: Vec<_> = (columns.iter().enumerate())
            .filter(|(_, column)| column.worst > 0.0)
            .map(|(x, column)| (x, column.mean, column.worst))
            .collect();
        assert_eq!(
            filled,
            [(99, 90.0, 90.0), (249, 7.0, 10.0), (299, 6.0, 6.0)]
        );
        assert_eq!(top(&columns), 100.0);
        assert_eq!(top(&columns[200..]), 20.0);
        assert_eq!(
            top(&[Column {
                mean: 0.0,
                worst: 9999.0
            }]),
            5000.0
        );
    }

    /// The line of a frame at 60 a second is dashed, clear of the words.
    #[test]
    fn a_smooth_frame_has_a_line() {
        let theme = UiTheme::default();
        let pixels = paint(&[Column::default(); COLUMNS], 10, 50.0, &theme);
        let drawn: Vec<_> = (pixels.chunks(4).enumerate())
            .filter(|(_, pixel)| pixel[3] > 0)
            .map(|(at, _)| (at % COLUMNS, 9 - at / COLUMNS))
            .collect();
        assert_eq!(drawn[..3], [(64, 6), (65, 6), (68, 6)]);
        assert!(drawn.iter().all(|&(_, up)| up == 6));
    }

    #[test]
    fn hitches_stand_out() {
        let theme = UiTheme::default();
        let columns = [
            Column {
                mean: 5.0,
                worst: 10.0,
            },
            Column {
                mean: 40.0,
                worst: 40.0,
            },
        ];
        // 5 ms is 3 high, 10 is 4, a smooth frame's 6 and 40 is 9.
        let pixels = paint(&columns, 10, 50.0, &theme);
        let at = |x: usize, up: usize| {
            let start = ((9 - up) * 2 + x) * 4;
            pixels[start..start + 4].to_vec()
        };
        let is = |color: Color| color.to_srgba().to_u8_array().to_vec();
        assert_eq!(at(0, 0), is(theme.progress));
        assert_eq!(at(0, 2), is(theme.progress));
        assert_eq!(at(0, 3), is(theme.made_first));
        assert_eq!(at(0, 4), [0; 4]);
        assert_eq!(at(1, 5), is(theme.progress));
        assert_eq!(at(1, 6), is(theme.missing));
        assert_eq!(at(1, 8), is(theme.missing));
        assert_eq!(at(1, 9), [0; 4]);
    }
}
