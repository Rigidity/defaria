// The hand in first person and what it holds (crates/defaria_client/src/hand/material.rs):
// a texture times the vertex colours, tinted by the light at the eyes.
//
// The hand's transforms are from the eyes, not from the world's origin
// as other meshes' are, so they go straight through the projection. Its
// place in the world never comes into it: an f32 hasn't the digits to say
// that to within a pixel of something this close.
//
// It's always drawn in the same field of view, whatever the world's is, or a
// wide one would stretch it and a narrow one fill the screen with it.

import bevy_pbr::render::forward_io::{Vertex, decompress_vertex};
import bevy_pbr::render::mesh_functions::get_world_from_local;
import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::view_transformations::position_view_to_clip;

// How much the hand's field of view (`fly_camera::FOV`, 70 degrees up and
// down) magnifies: 1 / tan(35 degrees).
const HAND_ZOOM = 1.428148;

struct Look {
    // The light's linear colour.
    tint: vec4<f32>,
    // The least alpha drawn, solid; 0 to blend by it instead.
    cutoff: f32,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> look: Look;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var pixels: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var pixels_sampler: sampler;

struct Drawn {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vertex(packed: Vertex) -> Drawn {
    let corner = decompress_vertex(packed, packed.instance_index);
    let view_from_local = get_world_from_local(packed.instance_index);
    var out: Drawn;
    out.position = position_view_to_clip((view_from_local * vec4<f32>(corner.position, 1.0)).xyz);
    let zoom = HAND_ZOOM / view.clip_from_view[1][1];
    out.position = vec4<f32>(out.position.xy * zoom, out.position.zw);
    out.uv = corner.uv;
    out.color = corner.color;
    return out;
}

@fragment
fn fragment(in: Drawn) -> @location(0) vec4<f32> {
    var color = look.tint * in.color * textureSample(pixels, pixels_sampler, in.uv);
    if look.cutoff > 0.0 {
        if color.a < look.cutoff {
            discard;
        }
        color.a = 1.0;
    }
    return color;
}
