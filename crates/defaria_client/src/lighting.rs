//! The colour light gives what isn't a chunk (particles, dropped items),
//! worked out on the CPU as `assets/shaders/voxel.wesl` works it out for
//! blocks, so they match what they're next to.

pub(crate) mod placed;
use bevy::prelude::*;
use defaria_core::light::{Light, MAX_LIGHT};

// Rendering only. Stretch the tail below level 10 while keeping the
// first few steps of a bright light and the whole curve of dim glows.
// Keep in step with voxel.wesl.
pub(crate) const BRIGHT: u8 = 13;
pub(crate) const EXTRA: u8 = 7;
pub(crate) const KNEE: u8 = 10;

pub(crate) fn reach(peak: f32) -> f32 {
    if peak >= f32::from(BRIGHT) {
        peak + f32::from(EXTRA)
    } else {
        peak
    }
}

/// Each level of light down is this much dimmer.
const LEVEL_FALLOFF: f32 = 0.85;
/// The least light anything gets, so unlit caves aren't pure black.
const AMBIENT: f32 = 0.025;

/// How bright a light level looks: 0 at level 0, 1 at level 15.
#[cfg(test)]
fn brightness(level: u8) -> f32 {
    power(f32::from(level))
}

fn power(level: f32) -> f32 {
    let darkest = LEVEL_FALLOFF.powf(MAX_LIGHT as f32);
    let scaled = LEVEL_FALLOFF.powf(MAX_LIGHT as f32 - level.clamp(0., MAX_LIGHT as f32));
    (scaled - darkest) / (1.0 - darkest)
}

/// The source's linear color at unit peak and its authored peak.
/// Fade the peak alone so the weaker channels keep their proportions.
pub(crate) fn tint(levels: Vec3) -> Vec4 {
    let reach = levels.max_element();
    let rgb = Vec3::from_array(levels.to_array().map(power));
    (rgb / rgb.max_element().max(f32::EPSILON)).extend(reach)
}

/// The same mix as `surface_light` in voxel.wesl. Work in linear RGB after
/// falloff. A saturated light can have the same reach as white and much
/// less luminance. Bring it up toward three quarters of its peak, adding
/// one part neutral light to two parts of its own color. The neutral part
/// keeps detail visible even on surfaces that absorb the dominant color.
pub fn lit_color(sky: LinearRgba, light: Light) -> Color {
    sampled_color(sky, light.into())
}

pub(crate) fn sampled_color(sky: LinearRgba, light: placed::Sample) -> Color {
    let [s, r, g, b] = light.levels(0).map(|v| power(f32::from(v) / 17.));
    let sky = sky.to_vec4().truncate() * s;
    let block = Vec3::new(r, g, b);
    let peak = block.max_element();
    let y = block.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    // Bound the divisor by the same expression at ambient grey, so
    // near-black light fades away and zero never divides by zero.
    let gain = (0.75 * peak - y).max(0.0) / (peak + 2.0 * y).max(3.0 * AMBIENT);
    let lift = (Vec3::splat(peak) + 2.0 * block) * gain;
    let lit = block + lift * (Vec3::ONE - sky);
    let rgb = sky.max(lit).max(Vec3::splat(AMBIENT));
    Color::linear_rgb(rgb.x, rgb.y, rgb.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Full sky light by day is full brightness, the sky's colour at
    /// night, and in the dark only the ambient, but a lamp's block light
    /// shows.
    #[test]
    fn light_colors_as_blocks_are_lit() {
        let day = LinearRgba::WHITE;
        let night = LinearRgba::rgb(0.1, 0.1, 0.2);
        let linear = |color: Color| color.to_linear().to_f32_array();
        assert_eq!(
            linear(lit_color(day, Light::new(15, [0; 3])))[..3],
            [1.0; 3]
        );
        let dim = linear(lit_color(night, Light::new(15, [0; 3])));
        assert!(
            (dim[0] - 0.1).abs() < 1e-5 && (dim[2] - 0.2).abs() < 1e-5,
            "{dim:?}"
        );
        assert_eq!(linear(lit_color(day, Light::DARK))[..3], [AMBIENT; 3]);
        let lamp = linear(lit_color(night, Light::new(0, [15, 0, 0])));
        assert!(lamp[0] > lamp[1] && lamp[1] == lamp[2]);
        // Each level down dimmer than the last.
        assert!(brightness(14) < 1.0 && brightness(13) < brightness(14));
        assert_eq!(brightness(0), 0.0);
    }

    fn light_rgb(sky: LinearRgba, levels: [u8; 3]) -> Vec3 {
        lit_color(sky, Light::new(15, levels))
            .to_linear()
            .to_vec4()
            .truncate()
    }

    #[test]
    fn primaries_keep_their_color_and_light_the_way_at_each_distance() {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let mut previous = 0.0;
            for level in 1..=MAX_LIGHT {
                let levels = axis.as_uvec3().to_array().map(|v| v as u8 * level);
                let rgb = light_rgb(LinearRgba::BLACK, levels);
                let white = light_rgb(LinearRgba::BLACK, [level; 3]);
                let y = rgb.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                assert!(
                    y >= 2.0 / 3.0 * white.x && y <= white.x + 1e-5,
                    "{levels:?}: {rgb}"
                );
                assert!(y >= previous);
                previous = y;
                if level >= 4 {
                    assert!(rgb.dot(axis) > 3.0 * rgb.min_element(), "{levels:?}: {rgb}");
                }
                assert_eq!(light_rgb(LinearRgba::WHITE, levels), Vec3::ONE);
            }
        }
    }

    #[test]
    fn balanced_light_preserves_neutrals_and_mixed_hues() {
        let night = LinearRgba::rgb(0.06, 0.08, 0.16);
        for level in 0..=MAX_LIGHT {
            let sky = Vec3::new(0.06, 0.08, 0.16);
            let white = Vec3::splat(brightness(level));
            assert_eq!(light_rgb(night, [level; 3]), white.max(sky));
        }
        let warm = [15, 14, 12];
        assert_eq!(
            light_rgb(night, warm),
            Vec3::from_array(warm.map(brightness))
        );
        // A red and a blue source meet in a cave. Neither should win.
        let mix = light_rgb(LinearRgba::BLACK, [9, 0, 9]);
        assert_eq!(mix.x, mix.z);
        assert!(mix.x > 3.0 * mix.y);
        // Even where moonlight masks a channel, the pool should stand out.
        let blue = light_rgb(night, [0, 0, 8]);
        assert!(blue.z > 2.0 * blue.y && blue.y > night.green);
    }
}
