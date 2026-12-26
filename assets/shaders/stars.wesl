// The far stars behind the pause menu: small squares scattered at random,
// the same every time. Bindings must match `StarsMaterial` in
// crates/defaria_client/src/star_chart.rs.

import bevy_ui_render::ui_vertex_output::UiVertexOutput;

struct Stars {
    space: vec4<f32>,
    star: vec4<f32>,
}

@group(1) @binding(0) var<uniform> stars: Stars;

// One star or none in each square this many of the UI's pixels across.
const CELL: f32 = 32.0;
// The UI's pixels down the window, about: they're scaled to fit it.
const DOWN: f32 = 720.0;
// How far across the pause menu's words reach.
const WORDS: f32 = 250.0;

fn random(cell: vec2<f32>) -> vec4<f32> {
    var p = fract(cell.xyxy * vec4(0.1031, 0.1030, 0.0973, 0.1099));
    p += dot(p, p.wzxy + 33.33);
    return fract((p.xxyz + p.yzzw) * p.zywx);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    // Whole pixels of the window, so the squares stay sharp.
    let scale = max(1.0, round(in.size.y / DOWN));
    let at = floor(in.uv * in.size / scale);
    let cell = floor(at / CELL);
    let r = random(cell);
    // Two pixels in from the far edges, for the bigger ones to fit.
    let star = floor(r.xy * (CELL - 2.0));
    let inside = at - cell * CELL - star;
    // Faint and small by the words down the left, where a bright one would
    // read as a full stop.
    let clear = smoothstep(WORDS, WORDS * 1.6, at.x);
    let across = select(1.0, 2.0, r.w > 0.8 && clear > 0.0);
    let on = r.z < 0.45 && all(inside >= vec2(0.0)) && all(inside < vec2(across));
    let bright = select(0.0, (0.12 + 0.5 * r.w * r.w) * mix(0.3, 1.0, clear), on);
    return vec4(mix(stars.space.rgb, stars.star.rgb, bright), 1.0);
}
