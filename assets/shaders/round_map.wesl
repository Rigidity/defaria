// A tile of a round map: its image, cut off outside the map's circle, which
// the UI can't do itself. Bindings must match `RoundTile` in
// crates/defaria_client/src/map/draw.rs.

import bevy_ui_render::ui_vertex_output::UiVertexOutput;

// The circle's middle and its radius, in the window's pixels.
@group(1) @binding(0) var<uniform> circle: vec4<f32>;
@group(1) @binding(1) var tile: texture_2d<f32>;
@group(1) @binding(2) var nearest: sampler;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(tile, nearest, in.uv);
    let inside = clamp(circle.z - distance(in.position.xy, circle.xy) + 0.5, 0.0, 1.0);
    return vec4(color.rgb, color.a * inside);
}
