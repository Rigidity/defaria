//! The colour light gives what isn't a chunk (particles, dropped items),
//! worked out on the CPU as `assets/shaders/voxel.wesl` works it out for
//! blocks, so they match what they're next to.

use bevy::prelude::*;
use defaria_core::light::{Light, MAX_LIGHT};

/// Each level of light down is this much dimmer.
const LEVEL_FALLOFF: f32 = 0.85;
/// The least light anything gets, so unlit caves aren't pure black.
const AMBIENT: f32 = 0.025;

/// How bright a light level looks: 0 at level 0, 1 at level 15.
fn brightness(level: u8) -> f32 {
    let darkest = LEVEL_FALLOFF.powf(MAX_LIGHT as f32);
    let scaled = LEVEL_FALLOFF.powf((MAX_LIGHT - level.min(MAX_LIGHT)) as f32);
    (scaled - darkest) / (1.0 - darkest)
}

/// The colour `light` gives: per channel, the brighter of the sky light
/// (`sky`, the sky's linear colour at full strength) and the block light,
/// and never less than the ambient.
pub fn lit_color(sky: LinearRgba, light: Light) -> Color {
    let sky_level = brightness(light.get(0));
    let [r, g, b] = [1, 2, 3].map(|channel| brightness(light.get(channel)));
    let channel = |sky: f32, block: f32| (sky * sky_level).max(block).max(AMBIENT);
    Color::LinearRgba(LinearRgba::rgb(
        channel(sky.red, r),
        channel(sky.green, g),
        channel(sky.blue, b),
    ))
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
        assert_eq!(lamp[..3], [1.0, AMBIENT, AMBIENT]);
        // Each level down dimmer than the last.
        assert!(brightness(14) < 1.0 && brightness(13) < brightness(14));
        assert_eq!(brightness(0), 0.0);
    }
}
