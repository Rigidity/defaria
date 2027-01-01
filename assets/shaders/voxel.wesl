// Chunk shader: the block texture array, lit by the light baked into the
// mesh and by the dynamic lights.
//
// A dynamic light is measured like block light, from where it is: its
// level less its distance, less its detour at the voxel a face is lit
// from (the voxel in front of a face on its block's boundary, else its
// own, as the mesher picks and flags in the vertex: LIT_FROM_FRONT). The
// detour says how much farther the light had to go to get there than
// straight, through the voxels by block light's rules, or that it
// doesn't get there (see crates/defaria_client/src/dynamic_light/reach.rs).
// So it stops at walls and goes around corners.
//
// Bindings must match `VoxelMaterial` in crates/defaria_client/src/voxel_material.rs, and the
// vertex attributes the locations its `specialize` gives them.
//
// Vertices are packed (see crates/defaria_client/src/meshing/packed.rs): four words naming
// the voxel in the chunk, a corner of a face in the model face table
// (`faces`, which holds where the corner sits in the voxel, its texture
// coordinates, the face's normal and texture), the corner's light and
// ambient occlusion and the face's twist, and a fluid face's height; and a
// fluid face's flow. The fragment stage blends a face's four corners'
// light and occlusion bilinearly: the GPU interpolates each vertex's own
// corner across its triangle, and `untwist` takes off what that differs
// from the bilinear blend, from the face's twist. Interpolating alone
// would blend across each of the quad's two triangles separately, which
// shows the diagonal as bands and creases.
//
// Animated textures: a texture's first frame is the array layer of its own
// index, and its other frames come after every texture's first. The
// `animations` table (see `block_texture::Animations` in
// crates/defaria_client/src/block_texture.rs) says, per texture, how many frames it has, where
// the rest are, and how it moves; the time comes from Bevy's globals, so
// animating needs no remeshing or uploads.
//
// Fluid faces take their texture coordinates from where they are, wrapping
// every block (WRAPPED, at the mesh's scale: a block of the world, however
// big its voxels), and flowing ones (FLOWING) move their texture by a
// flow map: a flow vector at each vertex, which the mesher averages over
// the voxels sharing the corner (see crates/defaria_client/src/meshing/scroll.rs), blended across
// the face, so the flow runs on continuously from tile to tile. Two
// samples half a cycle apart, each pushed along the flow and pulled back
// once a cycle, cross-fade so neither's reset or stretching shows.
//
// Distance fog comes from the camera's `DistanceFog` (see crates/defaria_client/src/fog.rs), in the
// view's bindings, when it has one. It's a cylinder around the camera, like
// the loaded world: `be` holds how far it reaches sideways, up and down, and
// `bi.x` where it starts thickening, as a fraction of that. For cave
// meshes `bi.yz` hold the full-resolution radius and vertical extent.

import bevy_pbr::render::mesh_functions::{get_tag, get_world_from_local, mesh_position_local_to_world, mesh_normal_local_to_world};
import bevy_pbr::render::view_transformations::position_world_to_clip;

const MAX_DYNAMIC_LIGHTS: u32 = 16u;

struct DynamicLight {
    position: vec4<f32>,
    // The voxel at the corner of its box in `reach`.
    origin: vec4<i32>,
};

struct Lighting {
    // Sky light's linear colour at full strength; `w` how far out the
    // loaded land reaches, in blocks (see FAR_WATER_FROM).
    sky: vec4<f32>,
    dynamic_count: u32,
    dynamic: array<DynamicLight, MAX_DYNAMIC_LIGHTS>,
    // One linear tint per peak and curve at a position. position.w is
    // the longest reach, origin.w the number of sources at that point.
    sources: array<vec4<f32>>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var blocks: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var blocks_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<storage, read> lighting: Lighting;

// One texture's entry in the animation table. Must match
// `Animations::words` in crates/defaria_client/src/block_texture.rs.
struct Animation {
    // How many frames it steps through: 1 for a still texture.
    frames: u32,
    // The array layer of its second frame; the rest follow it.
    rest: u32,
    // Seconds a frame shows for.
    frame_time: f32,
    // Blocks a second it scrolls along a flowing face.
    scroll: f32,
    // 1 if each frame fades into the next.
    blend: u32,
    // A connected texture's first other piece's array layer, the rest
    // following it; 0 if it doesn't connect.
    pieces: u32,
    // The top rows can glow, independently of the frame sequence.
    rows: u32,
    glow: f32,
    rate: f32,
    foliage: f32,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<storage, read> animations: array<Animation>;

// One face of a block's model, wherever it's drawn. Must match
// `ModelFace::words` in crates/defaria_client/src/meshing/model_faces.rs.
struct ModelFace {
    // Each corner's position in its voxel, then its texture's u.
    corners: array<vec4<f32>, 4>,
    // Each corner's v.
    v: vec4<f32>,
    normal: vec3<f32>,
    // The texture's index.
    texture: u32,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<storage, read> faces: array<ModelFace>;

// Each dynamic light's detours, a box after another in the lights' order:
// 32 or 48 voxels a side, x fastest, then y, then z, a byte each, packed
// four to a word, lowest first, in parts of a level (REACH_PARTS). As in
// crates/defaria_client/src/dynamic_light/reach.rs.
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<storage, read> reach: array<u32>;
const REACH_SIZE: i32 = 32;
const LONG_SIZE: i32 = 48;
const REACH_PARTS: f32 = 16.0;
// The detour of a voxel a light doesn't reach, as it's kept.
const UNREACHED: f32 = 512.0;

// The packed vertex's fields: word, lowest bit and width. Must match
// crates/defaria_client/src/meshing/packed.rs.
const LIGHT: vec3<u32> = vec3<u32>(0u, 0u, 32u);
const LIGHT_TWIST_SKY: vec3<u32> = vec3<u32>(1u, 0u, 10u);
const LIGHT_TWIST_RED: vec3<u32> = vec3<u32>(1u, 10u, 10u);
const LIGHT_TWIST_GREEN: vec3<u32> = vec3<u32>(1u, 20u, 10u);
const LIGHT_TWIST_BLUE: vec3<u32> = vec3<u32>(2u, 0u, 10u);
const AO: vec3<u32> = vec3<u32>(1u, 30u, 2u);
const AO_TWIST: vec3<u32> = vec3<u32>(2u, 10u, 4u);
const VOXEL_X: vec3<u32> = vec3<u32>(2u, 14u, 4u);
const VOXEL_Y: vec3<u32> = vec3<u32>(2u, 18u, 4u);
const VOXEL_Z: vec3<u32> = vec3<u32>(2u, 22u, 4u);
const CORNER: vec3<u32> = vec3<u32>(2u, 26u, 2u);
const BACK: vec3<u32> = vec3<u32>(2u, 28u, 1u);
const FLOWING: vec3<u32> = vec3<u32>(2u, 29u, 1u);
const WRAPPED: vec3<u32> = vec3<u32>(2u, 30u, 1u);
const LIT_FROM_FRONT: vec3<u32> = vec3<u32>(2u, 31u, 1u);
const FACE: vec3<u32> = vec3<u32>(3u, 0u, 16u);
const HEIGHT: vec3<u32> = vec3<u32>(3u, 16u, 16u);
const PIECES: vec3<u32> = vec3<u32>(3u, 16u, 12u);
// A block's openings beside and above the fluid. Only fluids flow.
const AIR_SIDES: vec3<u32> = vec3<u32>(3u, 28u, 4u);
const AIR_ABOVE: vec3<u32> = vec3<u32>(2u, 29u, 1u);
// A block's height in HEIGHT's steps.
const HEIGHT_STEPS: f32 = 6144.0;
// The places a fall's corner can be: across a voxel, and steps up one.
const ACROSS: u32 = 17u;
const UP_STEPS: f32 = 192.0;

fn field(words: vec4<u32>, at: vec3<u32>) -> u32 {
    return extractBits(words[at.x], at.y, at.z);
}

// A field holding a signed number.
fn signed_field(words: vec4<u32>, at: vec3<u32>) -> f32 {
    return f32(extractBits(bitcast<i32>(words[at.x]), at.y, at.z));
}

// Light levels run from 0 to this.
const MAX_LIGHT: f32 = 15.0;
// Each level down is this much dimmer.
const LEVEL_FALLOFF: f32 = 0.85;
// The least light anything gets, so unlit caves aren't pure black.
const AMBIENT: f32 = 0.025;
// Brightness of a fully occluded corner (ambient occlusion level 0); level 3
// is open and fully bright.
const OCCLUDED: f32 = 0.3;
// A double-sided block's back face (BACK) is drawn this much farther away,
// as a share of its distance, so a neighbour's face in the same plane (a
// slab's side beside water or lava) wins the depth test instead of
// flickering with it.
const BACK_DEPTH_BIAS: f32 = 2e-5;
// So is every face of a fluid, front and back: its surface stands at a
// sixteenth of a block, as the tops of flat models do (a stone lying in a
// film of oil, a slab in a pond), and its sides are in the plane of its
// block's own. The block's face wins, near and far. Up close that's less
// than positions are rounded by, thousands of blocks from the world's
// middle, so they're farther by at least a gap in blocks too, far less than
// from one of a fluid's heights to the next.
const FLUID_DEPTH_BIAS: f32 = 1e-4;
const FLUID_DEPTH_GAP: f32 = 2e-3;
// The fragment stage's flags: a fluid face's texture coordinates wrap
// every block, and a flowing one's move.
const WRAPS: u32 = 1u;
const FLOWS: u32 = 2u;
// A face of distant land (a mesh whose voxels are bigger than a block).
const FAR: u32 = 4u;
// Where a connected face's pieces start in its flags: 3 bits a quarter.
const PIECES_SHIFT: u32 = 4u;
const SIDES_SHIFT: u32 = 16u;
// Openings in fluid_fall::SIDES order, then above.
const SIDES = array<vec3<i32>, 5>(
    vec3<i32>(-1, 0, 0), vec3<i32>(1, 0, 0),
    vec3<i32>(0, 0, -1), vec3<i32>(0, 0, 1), vec3<i32>(0, 1, 0),
);
// Distant land's water turns from translucent to opaque between these
// many times the loaded land's reach (`lighting.sky.w`) from the camera:
// its sea bed is too coarse to look like the real one through it (its
// steps and shallows are cells 2 to 32 blocks across), so further out it's
// drawn as deep water is, over nothing. Level 1's starts at the loaded
// land's edge, so where it meets the loaded water it's as translucent.
const FAR_WATER_FROM: f32 = 1.25;
const FAR_WATER_TO: f32 = 2.0;
// Seconds each of the flow map's two phases takes to push its sample along
// and start again.
const FLOW_CYCLE: f32 = 1.0;

struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) packed: vec4<u32>,
    // A fluid face's flow here, in its texture coordinates.
    // On a block lit from above opaque fluid: signed heights over its two planes.
    @location(1) flow: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // Where on the face: (0, 0) at its first corner, (1, 0) at the second,
    // (1, 1) at the third and (0, 1) at the fourth.
    @location(3) corner: vec2<f32>,
    // Sky, red, green and blue light levels, 0 to 15, interpolated between
    // the vertices' own corners, and the face's twist.
    @location(4) light: vec4<f32>,
    @location(5) @interpolate(flat) light_twist: vec4<f32>,
    // Ambient occlusion, 0 (fully occluded) to 3 (open), the same way.
    @location(6) occlusion: f32,
    @location(7) @interpolate(flat) occlusion_twist: f32,
    // The texture, then WRAPS, FLOWS and a connected face's pieces.
    @location(8) @interpolate(flat) face: vec2<u32>,
    // Flow for fluids. On blocks, heights over both planes and which
    // side of the fluid diagonal the point is on.
    @location(9) flow: vec3<f32>,
    // The voxel the face is lit from, in the world.
    @location(10) @interpolate(flat) lit_voxel: vec3<i32>,
    // Where the mesh is in fading in or out over other land (its tag; see
    // `fade_out_pixel`): 0 if it isn't.
    @location(11) @interpolate(flat) fade: u32,
};

// The horizontal axis along a side facing `normal`, a quarter turn from
// it. As `across` in crates/defaria_client/src/meshing/scroll.rs.
fn across(normal: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(-round(normal.z), 0.0, round(normal.x));
}

// A fluid face's texture coordinates at `position`: where it is along its
// plane. As `uv_at` in crates/defaria_client/src/meshing/scroll.rs.
fn uv_at(normal: vec3<f32>, position: vec3<f32>) -> vec2<f32> {
    if abs(normal.y) > 0.5 {
        return position.xz;
    }
    return vec2<f32>(dot(position, across(normal)), -position.y);
}

// Where corner `corner` of a face is: see `corner` in VertexOutput. As
// `corner_position` in crates/defaria_client/src/meshing/packed.rs.
fn corner_position(corner: u32) -> vec2<f32> {
    return vec2<f32>(select(0.0, 1.0, corner == 1u || corner == 2u), select(0.0, 1.0, corner >= 2u));
}

// Where a fall's corner is in its voxel. As `place_of` in
// crates/defaria_client/src/meshing/packed.rs.
fn fall_corner(steps: u32) -> vec3<f32> {
    let across = vec2<f32>(vec2<u32>(steps % ACROSS, (steps / ACROSS) % ACROSS)) / f32(ACROSS - 1u);
    return vec3<f32>(across.x, f32(steps / (ACROSS * ACROSS)) / UP_STEPS, across.y);
}

@vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let words = vertex.packed;
    let face = field(words, FACE);
    let corner = field(words, CORNER);
    let model = faces[face].corners[corner];
    let normal = faces[face].normal;
    let voxel = vec3<f32>(vec3<u32>(field(words, VOXEL_X), field(words, VOXEL_Y), field(words, VOXEL_Z)));
    let wrapped = field(words, WRAPPED) != 0u;
    var local = model.xyz;
    if wrapped {
        // A fluid's surface, at the height its neighbours set.
        let height = field(words, HEIGHT);
        local.y = local.y * f32(height) / HEIGHT_STEPS;
        if height > u32(HEIGHT_STEPS) {
            // A fall's corner, anywhere in the voxel.
            local = fall_corner(height - u32(HEIGHT_STEPS) - 1u);
        }
    }
    let position = voxel + local;
    let back = field(words, BACK) != 0u;

    let world_from_local = get_world_from_local(vertex.instance_index);
    let world_position = mesh_position_local_to_world(world_from_local, vec4<f32>(position, 1.0));
    out.position = position_world_to_clip(world_position.xyz);
    // Reversed depth: smaller is farther.
    let fluid = FLUID_DEPTH_BIAS + FLUID_DEPTH_GAP / max(out.position.w, 0.1);
    let bias = select(0.0, BACK_DEPTH_BIAS, back) + select(0.0, fluid, wrapped);
    out.position.z = out.position.z * (1.0 - bias);
    out.world_position = world_position.xyz;
    out.world_normal = mesh_normal_local_to_world(select(normal, -normal, back), vertex.instance_index);
    // A fluid's texture wraps every block of the world, however big the
    // mesh's voxels are (a tile of distant land's are 2 or more blocks).
    // Its origin is a whole number of blocks, so the wrap lines up without
    // it, and the numbers stay small.
    let scale = length(world_from_local[0].xyz);
    out.uv = select(vec2<f32>(model.w, faces[face].v[corner]), uv_at(normal, position * scale), wrapped);
    out.corner = corner_position(corner);
    out.light = unpack4x8unorm(field(words, LIGHT)) * MAX_LIGHT;
    out.light_twist = vec4<f32>(
        signed_field(words, LIGHT_TWIST_SKY),
        signed_field(words, LIGHT_TWIST_RED),
        signed_field(words, LIGHT_TWIST_GREEN),
        signed_field(words, LIGHT_TWIST_BLUE),
    ) / 255.0 * MAX_LIGHT;
    out.occlusion = f32(field(words, AO));
    out.occlusion_twist = signed_field(words, AO_TWIST);
    // HEIGHT's bits hold the pieces on every face but a fluid's.
    let pieces = select(field(words, PIECES), 0u, wrapped);
    let far = select(0u, FAR, scale > 1.5);
    let openings = field(words, AIR_SIDES) | (field(words, AIR_ABOVE) << 4u);
    let sides = select(openings, 0u, wrapped);
    let flowing = wrapped && field(words, FLOWING) != 0u;
    let flags = select(0u, WRAPS, wrapped) | select(0u, FLOWS, flowing) | far;
    out.face = vec2<u32>(faces[face].texture, flags | (pieces << PIECES_SHIFT) | (sides << SIDES_SHIFT));
    let front = select(vec3<f32>(0.0), round(normal), field(words, LIT_FROM_FRONT) != 0u);
    let lit = mesh_position_local_to_world(world_from_local, vec4<f32>(voxel + 0.5 + front, 1.0));
    out.lit_voxel = vec3<i32>(floor(lit.xyz));
    out.flow = vec3<f32>(vertex.flow, local.x + local.z - 1.0);
    out.fade = get_tag(vertex.instance_index);
    return out;
}

// Discards a pixel at `position` (in the framebuffer) of a mesh whose tag
// is `fade` that its fade leaves out: as `far::fade::drawn` decides,
// against a 4x4 ordered dither's threshold, so a mesh fading in and one
// fading out at the same point between them draw every pixel once. Only
// the fading materials (FADING) do: a `discard` anywhere in a shader costs
// every pixel drawn with it, on some GPUs.
const FADING_OUT: u32 = 256u;
const CAVE: u32 = 512u;
@if(FADING)
fn fade_out_pixel(fade: u32, position: vec2<f32>) {
    if fade == 0u {
        return;
    }
    var bayer = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let at = vec2<u32>(position) % vec2<u32>(4u);
    let threshold = (bayer[at.y * 4u + at.x] + 0.5) / 16.0;
    let progress = f32((fade & 255u) - 1u) / 254.0;
    let out = (fade & FADING_OUT) != 0u;
    if (threshold < progress) == out {
        discard;
    }
}
@if(!FADING)
fn fade_out_pixel(fade: u32, position: vec2<f32>) {
}

// The bilinear blend of a face's four corners at `corner`, from the value
// interpolated between the vertices of the triangle it's in and the
// face's twist (c0 - c1 + c2 - c3). As `untwist` in
// crates/defaria_client/src/meshing/packed.rs.
fn untwist(interpolated: vec4<f32>, twist: vec4<f32>, corner: vec2<f32>) -> vec4<f32> {
    return interpolated - min(corner.x, corner.y) * (1.0 - max(corner.x, corner.y)) * twist;
}

// How bright a light level looks: 0 at level 0, 1 at level 15, each level
// LEVEL_FALLOFF times the one above.
fn brightness(level: vec3<f32>) -> vec3<f32> {
    let darkest = pow(LEVEL_FALLOFF, MAX_LIGHT);
    let scaled = pow(vec3<f32>(LEVEL_FALLOFF), MAX_LIGHT - clamp(level, vec3<f32>(0.0), vec3<f32>(MAX_LIGHT)));
    return (scaled - darkest) / (1.0 - darkest);
}

// Match lighting.rs. After falloff and overlaps, aim for at least 75%
// of the peak in linear luminance. Each unit of gain adds peak + 2*y
// in luminance, retaining the hue without needing huge channel values.
// Fade the correction out in daylight. White and unlit areas get none.
fn surface_light(sky: vec3<f32>, block: vec3<f32>) -> vec3<f32> {
    let peak = max(block.x, max(block.y, block.z));
    let y = dot(block, vec3<f32>(0.2126, 0.7152, 0.0722));
    let gain = max(0.75 * peak - y, 0.0) / max(peak + 2.0 * y, 3.0 * AMBIENT);
    let lift = (peak + 2.0 * block) * gain;
    let lit = block + lift * (1.0 - sky);
    return max(max(sky, lit), vec3<f32>(AMBIENT));
}

// Dynamic light `light`'s detour at world voxel `voxel`, in parts of a
// level: UNREACHED outside its box.
fn detour_at(base: u32, size: i32, origin: vec3<i32>, voxel: vec3<i32>) -> f32 {
    let at = voxel - origin;
    if any(at < vec3<i32>(0)) || any(at >= vec3<i32>(size)) {
        return UNREACHED;
    }
    let index = u32(at.x + size * (at.y + size * at.z));
    let word = reach[base + index / 4u];
    let packed = f32(extractBits(word, (index % 4u) * 8u, 8u));
    if packed == 255.0 { return UNREACHED; }
    if size == LONG_SIZE { return max(packed, 2.0 * (packed - 64.0)); }
    return packed;
}

// Dynamic light `light`'s detour where `front` is (half a block in front
// of a face), in the voxel `voxel` the face is lit from: that voxel's,
// blended bilinearly with its neighbours' across the face's plane, as the
// mesher blends block light between a face's corners, so a shadow's edge
// is soft. As the mesher does, neighbours the light doesn't reach (solid
// blocks) are left out, and so is the diagonal one when neither between
// is reached, so light doesn't round a wall's corner. In parts of a level;
// UNREACHED if it doesn't reach the voxel itself.
fn detour(base: u32, size: i32, origin: vec3<i32>, voxel: vec3<i32>, front: vec3<f32>, normal: vec3<f32>) -> f32 {
    let own = detour_at(base, size, origin, voxel);
    let axis = abs(normal);
    if own >= UNREACHED || max(axis.x, max(axis.y, axis.z)) < 0.99 {
        return own;
    }
    // Across the plane: the two axes the normal isn't.
    let flat_axis = step(vec3<f32>(0.99), axis);
    let offset = clamp((front - (vec3<f32>(voxel) + 0.5)) * (1.0 - flat_axis), vec3<f32>(-0.5), vec3<f32>(0.5));
    let toward = vec3<i32>(sign(offset));
    let a = select(vec3<i32>(1, 0, 0), vec3<i32>(0, 1, 0), flat_axis.x > 0.5);
    let b = select(vec3<i32>(0, 0, 1), vec3<i32>(0, 1, 0), flat_axis.z > 0.5);
    let ta = abs(dot(offset, vec3<f32>(a)));
    let tb = abs(dot(offset, vec3<f32>(b)));
    var total = own * (1.0 - ta) * (1.0 - tb);
    var weight = (1.0 - ta) * (1.0 - tb);
    let along_a = detour_at(base, size, origin, voxel + toward * a);
    let along_b = detour_at(base, size, origin, voxel + toward * b);
    var diagonal = UNREACHED;
    if along_a < UNREACHED || along_b < UNREACHED {
        diagonal = detour_at(base, size, origin, voxel + toward * (a + b));
    }
    let taps = array<f32, 3>(along_a, along_b, diagonal);
    let weights = array<f32, 3>(ta * (1.0 - tb), (1.0 - ta) * tb, ta * tb);
    for (var t = 0u; t < 3u; t = t + 1u) {
        if taps[t] < UNREACHED {
            total = total + taps[t] * weights[t];
            weight = weight + weights[t];
        }
    }
    return total / weight;
}

// One shadow field per location. Attenuate each source independently
// before combining the linear colors, including a cap and lamp at the eyes.
fn dynamic_light(position: vec3<f32>, normal: vec3<f32>, voxel: vec3<i32>, sides: u32) -> vec3<f32> {
    var result = vec3<f32>(0.0);
    let front = position + normal * 0.5;
    var next_box = 0u;
    var next_source = 0;
    for (var i = 0u; i < min(lighting.dynamic_count, MAX_DYNAMIC_LIGHTS); i = i + 1u) {
        let light = lighting.dynamic[i];
        let away = distance(light.position.xyz, front);
        let brightest = light.position.w;
        let size = select(REACH_SIZE, LONG_SIZE, brightest > MAX_LIGHT);
        let first = next_source;
        next_source += light.origin.w;
        let base = next_box;
        next_box += u32(size * size * size) / 4u;
        if away >= brightest {
            continue;
        }
        var around = UNREACHED;
        if sides == 0u {
            around = detour(base, size, light.origin.xyz, voxel, front, normal);
        } else {
            // A light above the film can be inside the voxel itself
            // (which blocks its spread), or reach it through an opening.
            around = detour_at(base, size, light.origin.xyz, voxel);
            for (var side = 0u; side < 5u; side = side + 1u) {
                if (sides & (1u << side)) != 0u {
                    around = min(around, detour_at(base, size, light.origin.xyz, voxel + SIDES[side]));
                }
            }
        }
        if around >= UNREACHED {
            continue;
        }
        let to_light = light.position.xyz - position;
        let facing = saturate(1.0 + 2.0 * dot(normal, to_light) / max(length(to_light), 1e-4));
        let cost = away + around / REACH_PARTS;
        for (var j = 0; j < light.origin.w; j = j + 1) {
            let source = lighting.sources[first + j];
            var level = source.w - cost;
            if source.w < 0.0 {
                let peak = -source.w;
                let budget = peak + min(peak, 7.0) - cost;
                level = max(budget - 7.0, budget * 0.5);
            }
            level = max(level, 0.0) * facing;
            result = max(result, source.rgb * brightness(vec3<f32>(level)));
        }
    }
    return result;
}

// Crisp pixels from a linear-filtering sampler. Close up, each screen pixel
// covers less than a texel: snap the UV to the nearest texel centre, except
// within one screen pixel of a texel edge, where it blends across the edge.
// That gives hard pixel edges without the stair-step aliasing of nearest
// filtering. Far away, a texel is smaller than a pixel, the snap does
// nothing, and the mipmaps take over. `texels_per_pixel` is how many
// texels a screen pixel covers, capped at 1, where the snap becomes the
// identity; it's worked out once (derivatives need uniform control flow)
// and serves the flow map's shifted samples too.
fn pixel_art_uv(uv: vec2<f32>, size: vec2<f32>, texels_per_pixel: vec2<f32>) -> vec2<f32> {
    let texel = uv * size;
    let edge = floor(texel + 0.5);
    let offset = clamp((texel - edge) / texels_per_pixel, vec2<f32>(-0.5), vec2<f32>(0.5));
    return (edge + offset) / size;
}

struct Frame {
    layer: u32,
    next: u32,
    fade: f32,
};

// The array layer of texture `texture`'s frame `frame`.
fn frame_layer(texture: u32, animation: Animation, frame: u32) -> u32 {
    return select(animation.rest + frame - 1u, texture, frame == 0u);
}

// What texture `texture` shows `time` seconds in: frame after frame, each
// for its frame time, fading into the next if it blends. As
// `Animations::frame_at` in crates/defaria_client/src/block_texture.rs.
fn animated_frame(texture: u32, animation: Animation, time: f32) -> Frame {
    var out: Frame;
    out.layer = texture;
    out.next = texture;
    out.fade = 0.0;
    if animation.frames > 1u {
        let steps = time / animation.frame_time;
        let frame = u32(floor(steps)) % animation.frames;
        out.layer = frame_layer(texture, animation, frame);
        out.next = frame_layer(texture, animation, (frame + 1u) % animation.frames);
        out.fade = select(0.0, fract(steps), animation.blend != 0u);
    }
    return out;
}

// The frame a quarter of a connected face shows: the same quarter of the
// piece the mesher chose for it (see crates/defaria_client/src/meshing/connect.rs),
// or the texture's own look. Quarters in the order of `QUARTERS` there.
fn connected_frame(frame: Frame, animation: Animation, pieces: u32, uv: vec2<f32>) -> Frame {
    var out = frame;
    let quarter = select(0u, 1u, uv.x >= 0.5) + select(0u, 2u, uv.y >= 0.5);
    let piece = (pieces >> (3u * quarter)) & 7u;
    if piece != 0u && animation.pieces != 0u {
        out.layer = animation.pieces + piece - 1u;
        out.next = out.layer;
    }
    return out;
}

// Samples `frame` at `uv`, faded into the next frame if it blends. Explicit
// gradients (the unshifted UV's, so mip level and anisotropy follow how
// the face is seen), so sampling needn't be in uniform control flow, and
// only blending textures pay for the second sample.
fn sample_frame(uv: vec2<f32>, frame: Frame, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    var texel = textureSampleGrad(blocks, blocks_sampler, uv, i32(frame.layer), ddx, ddy);
    if frame.fade > 0.0 {
        let next = textureSampleGrad(blocks, blocks_sampler, uv, i32(frame.next), ddx, ddy);
        texel = mix(texel, next, frame.fade);
    }
    return texel;
}

// The alpha a texel is drawn with. Cut-out faces use alpha to coverage
// with multisampling: the alpha is sharpened by how fast it changes across
// the screen, so a hole's edge is about one pixel wide at any distance and
// the samples smooth it. (The block texture's mipmaps keep each tile's
// coverage, so cut-outs don't fade away with distance.) Without
// multisampling they're an alpha test. Opaque and blended faces keep their
// alpha.
@if(ALPHA_TO_COVERAGE)
fn cut_out(alpha: f32) -> f32 {
    return (alpha - 0.5) / max(fwidth(alpha), 1e-4) + 0.5;
}
@if(MAY_DISCARD)
fn cut_out(alpha: f32) -> f32 {
    if alpha < 0.5 {
        discard;
    }
    return 1.0;
}
@if(!ALPHA_TO_COVERAGE && !MAY_DISCARD)
fn cut_out(alpha: f32) -> f32 {
    return alpha;
}

// Fades `color` into the fog with distance from the camera.
@if(DISTANCE_FOG)
fn fogged(color: vec3<f32>, position: vec3<f32>, tag: u32) -> vec3<f32> {
    let fog = bevy_pbr::render::mesh_view_bindings::fog;
    let offset = position - bevy_pbr::render::mesh_view_bindings::view.world_position;
    // How far through the cylinder: 1 on its surface.
    var depth = max(
        length(offset.xz) / fog.be.x,
        max(offset.y / fog.be.y, -offset.y / fog.be.z),
    );
    // Below the land only full-resolution chunks exist. Fade their
    // finite edges even when distant tiles extend the surface horizon.
    // The fluid override leaves bi.yz zero.
    if (tag & CAVE) != 0u && fog.bi.y > 0.0 {
        depth = max(depth, max(length(offset.xz) / fog.bi.y, abs(offset.y) / fog.bi.z));
    }
    let amount = smoothstep(fog.bi.x, 1.0, depth);
    return mix(color, fog.base_color.rgb, amount);
}
@else
fn fogged(color: vec3<f32>, position: vec3<f32>, tag: u32) -> vec3<f32> {
    return color;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    fade_out_pixel(in.fade & (CAVE - 1u), in.position.xy);
    let size = vec2<f32>(textureDimensions(blocks));
    let time = bevy_pbr::render::mesh_view_bindings::globals.time;
    let texture = in.face.x;
    let animation = animations[texture];
    let texels_per_pixel = clamp(fwidth(in.uv * size), vec2<f32>(1e-5), vec2<f32>(1.0));
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    let frame = connected_frame(animated_frame(texture, animation, time), animation, in.face.y >> PIECES_SHIFT, in.uv);
    var texel: vec4<f32>;
    if (in.face.y & FLOWS) != 0u {
        // The flow map: two samples pushed along the flow, half a cycle
        // apart, each pulled back to the start once a cycle. Each fades out
        // as it nears its reset, while the other is halfway.
        let phase = fract(time / FLOW_CYCLE);
        let shift = in.flow.xy * animation.scroll * FLOW_CYCLE;
        let first = fract(pixel_art_uv(in.uv - shift * phase, size, texels_per_pixel));
        let second = fract(pixel_art_uv(in.uv - shift * fract(phase + 0.5), size, texels_per_pixel));
        let a = sample_frame(first, frame, ddx, ddy);
        let b = sample_frame(second, frame, ddx, ddy);
        texel = mix(a, b, abs(1.0 - 2.0 * phase));
    } else {
        // Still: one sample, where the face is. A fluid face's coordinates
        // run on past its block, so they wrap.
        var uv = in.uv;
        if animation.foliage > 0.0 {
            // Mirror on the horizontal axis only. Hanging tips stay down.
            let cell = vec3<u32>(in.lit_voxel & vec3<i32>(31));
            let seed = dot(vec3<f32>(cell), vec3<f32>(0.618034, 0.414214, 0.732051));
            uv.x = select(uv.x, 1.0 - uv.x, fract(seed) < 0.5);
        }
        let snapped = pixel_art_uv(uv, size, texels_per_pixel);
        let wrapped = (in.face.y & WRAPS) != 0u;
        texel = sample_frame(select(snapped, fract(snapped), wrapped), frame, ddx, ddy);
    }

    let baked = untwist(in.light, in.light_twist, in.corner);
    let normal = normalize(in.world_normal);
    // Block and dynamic light combine like two block lights: the brighter
    // wins, per channel. Then the brighter of that and the sky.
    let block = max(brightness(baked.yzw), dynamic_light(in.world_position, normal, in.lit_voxel, in.face.y >> SIDES_SHIFT));
    let sky = lighting.sky.rgb * brightness(vec3<f32>(baked.x));
    // On a block crossing an opaque surface, only the part at or
    // above it gets the light of the air, including held lights.
    // The top splits at x + z = 1. On ordinary blocks both heights are zero.
    let gap = select(in.flow.x, in.flow.y, in.flow.z > 0.0);
    // Looking up from below, cover both the crossing pixel and the
    // fluid's depth bias in blocks. Up close the bias can span several
    // pixels. Ordinary walls have zero width here and stay lit.
    let below = bevy_pbr::render::mesh_view_bindings::view.world_position.y < in.world_position.y;
    let width = fwidth(gap);
    let bias = FLUID_DEPTH_GAP + FLUID_DEPTH_BIAS / in.position.w;
    let cutoff = select(0.0, width + bias, below && normal.y == 0.0 && width > 0.0);
    let submerged = (in.face.y & WRAPS) == 0u && gap < cutoff;
    let light = select(surface_light(sky, block), vec3<f32>(AMBIENT), submerged);
    let occlusion = untwist(vec4<f32>(in.occlusion), vec4<f32>(in.occlusion_twist), in.corner).x;
    let ao = mix(OCCLUDED, 1.0, occlusion / 3.0);
    if animation.foliage > 0.0 {
        // Two scales of continuous tint across adjoining blocks. Periods
        // divide the 32-block origin shift, including for distant tiles.
        let p = fract(in.world_position / 32.0) * 6.2831853;
        let variation = sin(dot(p, vec3<f32>(2.0, 1.0, 1.0))) * 0.6
            + sin(dot(p, vec3<f32>(-1.0, 0.0, 3.0))) * 0.4;
        let exposure = 0.17 * normal.y + 0.05 * normal.x + 0.04 * normal.z;
        let tint = vec3<f32>(0.21, 0.11, -0.04) * variation + vec3<f32>(exposure);
        texel = vec4<f32>(texel.rgb * (vec3<f32>(1.0) + animation.foliage * tint), texel.a);
        // Small holes in a coarse cell represent gaps through several
        // crowns. Close them gradually as the leaf pixels become subpixel.
        let footprint = max(length(ddx * size), length(ddy * size));
        let density = smoothstep(0.65, 2.8, footprint) * animation.foliage;
        texel.a = mix(texel.a, 1.0, density * 0.47);
    }
    var alpha = cut_out(texel.a);
    var color = texel.rgb * light * ao;
    if animation.rows > 0u && (in.face.y & WRAPS) == 0u {
        let row = floor(in.uv.y * size.y);
        if row < f32(animation.rows) {
            // The origin shifts in multiples of 32. Keep the same phase
            // across a shift, with a small delay up the rows of the tile.
            let cell = vec3<f32>(in.lit_voxel & vec3<i32>(31));
            let seed = fract(dot(cell, vec3<f32>(0.618034, 0.414214, 0.732051)));
            let t = time * animation.rate + row * 0.045;
            let waves = sin(6.2831853 * (t * vec3<f32>(1.0, 1.73, 0.47) + seed * vec3<f32>(1.0, 3.0, 5.0)));
            let pulse = dot(waves, vec3<f32>(0.48, 0.22, 0.30));
            color += texel.rgb * animation.glow * smoothstep(-0.75, 0.85, pulse);
        }
    }
    let reach = lighting.sky.w;
    if (in.face.y & (FAR | WRAPS)) == (FAR | WRAPS) && reach > 0.0 {
        // Far water: deep water's colour, the surface over the dark under
        // it, more and more opaque with distance (see FAR_WATER_FROM).
        let away = length(in.world_position.xz - bevy_pbr::render::mesh_view_bindings::view.world_position.xz);
        let opaque = smoothstep(FAR_WATER_FROM * reach, FAR_WATER_TO * reach, away);
        color = color * mix(1.0, alpha, opaque);
        alpha = mix(alpha, 1.0, opaque);
    }
    return vec4<f32>(fogged(color, in.world_position, in.fade), alpha);
}
