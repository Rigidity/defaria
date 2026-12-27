// The world made brighter or darker, as the player's settings have it
// (crates/defaria_client/src/video.rs): the picture the camera drew, before
// the interface goes over it. Black and white stay as they are, and what's
// between them is lifted or lowered, so nothing bright washes out.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct Brightness {
    // What each colour's light is raised to the power of.
    power: f32,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(0) @binding(2) var<uniform> brightness: Brightness;

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(picture, picture_sampler, in.uv);
    return vec4<f32>(pow(color.rgb, vec3<f32>(brightness.power)), color.a);
}
