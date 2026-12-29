//! The material the hand and what it holds are drawn with: a texture times
//! the mesh's vertex colours, tinted by the light at the eyes, in
//! `assets/shaders/hand.wesl`.
//!
//! What's drawn with it has its [`GlobalTransform`] measured from the eyes
//! (x right, y up, z back) rather than in the world, and the shader takes
//! it so. World positions are `f32`, which are 0.0001 blocks apart two
//! thousand blocks out: nothing beside a block, but several pixels of a hand
//! a tenth of a block away, which then shakes as the view turns and moves.

use bevy::{prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef};

/// The hand's shader, relative to `assets/`.
pub const SHADER_PATH: &str = "shaders/hand.wesl";

/// How much nearer than it is a see-through thing in hand is sorted, in
/// blocks: nearer than any of the world's see-through faces. It's sorted as
/// though it were at the origin the view is drawn around (`crate::origin`),
/// so this is more than the player can be from there. `meshing::draw_order`
/// knows what's in hand by it.
pub const DRAWN_LAST: f32 = 1e9;

pub struct HandMaterialPlugin;

impl Plugin for HandMaterialPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<HandMaterial>::default());
    }
}

/// How a part of the hand, or what it holds, is drawn. Bindings must match
/// the shader.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct HandMaterial {
    /// The light's linear colour, and the glow of a tool that's hot.
    #[uniform(0)]
    pub tint: LinearRgba,
    /// The least alpha drawn, solid; 0 if the alpha blends, or is all one.
    #[uniform(0)]
    cutoff: f32,
    /// White if there's none.
    #[texture(1)]
    #[sampler(2)]
    texture: Option<Handle<Image>>,
    alpha_mode: AlphaMode,
}

impl HandMaterial {
    /// Drawn with `texture`, whose alpha is cut out, blended or ignored as
    /// `alpha_mode` says, in light of colour `tint`.
    pub fn new(tint: LinearRgba, texture: Option<Handle<Image>>, alpha_mode: AlphaMode) -> Self {
        Self {
            tint,
            cutoff: match alpha_mode {
                AlphaMode::Mask(cutoff) => cutoff,
                _ => 0.0,
            },
            texture,
            alpha_mode,
        }
    }
}

impl Material for HandMaterial {
    fn vertex_shader() -> ShaderRef {
        SHADER_PATH.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }

    /// Only see-through things are sorted by it.
    fn depth_bias(&self) -> f32 {
        DRAWN_LAST
    }

    /// Bevy's shaders for the prepass and shadows would take the hand's
    /// transforms to be in the world.
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{content::assets_dir, player::WORLD_LIMIT};

    /// The shader declares the bindings the material provides, and draws
    /// from the eyes, with no world position on the way.
    #[test]
    fn the_shader_matches_the_material() {
        let shader = std::fs::read_to_string(assets_dir().join(SHADER_PATH)).unwrap();
        for line in [
            "@binding(0) var<uniform> look: Look;",
            "@binding(1) var pixels: texture_2d<f32>;",
            "@binding(2) var pixels_sampler: sampler;",
            "out.position = position_view_to_clip((view_from_local ",
        ] {
            assert!(shader.contains(line), "the shader doesn't say {line}");
        }
        assert!(!shader.contains("position_world_to_clip"));
    }

    /// The shader draws the hand in the field of view it was made for.
    #[test]
    fn the_hand_is_drawn_in_its_own_field_of_view() {
        let shader = std::fs::read_to_string(assets_dir().join(SHADER_PATH)).unwrap();
        let zoom = 1.0 / (crate::fly_camera::FOV.to_radians() / 2.0).tan();
        assert!(
            shader.contains(&format!("const HAND_ZOOM = {zoom:.6};")),
            "{zoom}"
        );
    }

    /// Wherever the player is, a see-through thing in hand is sorted nearer
    /// than everything in the world.
    #[test]
    fn whats_in_hand_is_drawn_last_everywhere() {
        // As far from the origin as a corner of the world, and then as far
        // as the camera sees.
        let furthest = WORLD_LIMIT as f32 * 3f32.sqrt() + crate::fly_camera::FAR;
        let hand = HandMaterial::new(LinearRgba::WHITE, None, AlphaMode::Blend);
        assert!(hand.depth_bias() > 2.0 * furthest);
    }

    /// Cut-out things are cut out by the shader, and only they are.
    #[test]
    fn the_shader_cuts_out_what_the_alpha_mode_says() {
        for (alpha_mode, cutoff) in [
            (AlphaMode::Mask(0.5), 0.5),
            (AlphaMode::Blend, 0.0),
            (AlphaMode::Opaque, 0.0),
        ] {
            let material = HandMaterial::new(LinearRgba::WHITE, None, alpha_mode);
            assert_eq!(material.cutoff, cutoff, "{alpha_mode:?}");
        }
    }
}
