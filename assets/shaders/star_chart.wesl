// The star chart on the pause menu: a star, the orbits round it, and what's
// on each. `layout` in crates/defaria_client/src/star_chart.rs says where
// everything goes, in the UI's pixels from the chart's top left; bindings
// must match its `Chart`.

import bevy_ui_render::ui_vertex_output::UiVertexOutput;

// Must match `MAX_ORBITS` and `MAX_MOONS` in the content crate.
const ORBITS: u32 = 12;
const MOONS: u32 = 16;

// What's on an orbit: `Kind`.
const NO_PLANET: f32 = 0.0;
const HERE: f32 = 2.0;

struct Chart {
    // The chart's size, the star's radius, and how many orbits.
    size: vec2<f32>,
    star_radius: f32,
    orbits: u32,
    star: vec4<f32>,
    line: vec4<f32>,
    unknown: vec4<f32>,
    here: vec4<f32>,
    // How far the orbit reaches across and down, and its `Kind`.
    orbit: array<vec4<f32>, ORBITS>,
    // The middle and radius of what's on it.
    disc: array<vec4<f32>, ORBITS>,
    // A planet's ground, shore and sea.
    ground: array<vec4<f32>, ORBITS>,
    shore: array<vec4<f32>, ORBITS>,
    sea: array<vec4<f32>, ORBITS>,
    // The moons of the planet the player's on: middle, radius (0: none).
    moon: array<vec4<f32>, MOONS>,
    moon_color: array<vec4<f32>, MOONS>,
}

@group(1) @binding(0) var<uniform> chart: Chart;

// How wide the lines are, and how far apart a dashed ring's dashes are.
const LINE: f32 = 2.0;
const DASH: f32 = 7.0;
// How big a planet's pixels are.
const PIXEL: f32 = 2.0;

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(p.xyx * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Smooth noise, 0 to 1.
fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let top = mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x);
    let bottom = mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x);
    return mix(top, bottom, u.y);
}

// How much of a pixel, `pixel` across, is within `distance` of an edge.
fn cover(distance: f32, pixel: f32) -> f32 {
    return clamp(0.5 - distance / pixel, 0.0, 1.0);
}

// About how far `p` is from the ellipse reaching `radii`, inside or out.
fn from_ellipse(p: vec2<f32>, radii: vec2<f32>) -> f32 {
    let k = length(p / radii);
    let slope = length(p / (radii * radii));
    return abs(k * (k - 1.0) / max(slope, 1e-5));
}

// `color` over what's drawn so far, both with their alpha multiplied in.
fn over(below: vec4<f32>, color: vec3<f32>, alpha: f32) -> vec4<f32> {
    return vec4(color * alpha, alpha) + below * (1.0 - alpha);
}

// A planet's land and sea, in big pixels, dark on the side away from the
// star, which is `to_star` of its middle.
fn planet(i: u32, p: vec2<f32>, radius: f32, to_star: vec2<f32>) -> vec3<f32> {
    let texel = floor(p / PIXEL);
    let seed = vec2(f32(i) * 17.0 + 5.0, f32(i) * 31.0);
    let height = 0.65 * noise(texel * 0.16 + seed) + 0.35 * noise(texel * 0.38 + seed.yx);
    var color = chart.ground[i].rgb;
    if height < 0.42 {
        color = chart.sea[i].rgb;
    } else if height < 0.47 {
        color = chart.shore[i].rgb;
    }
    color *= 0.85 + 0.3 * hash(texel + seed);
    let side = dot((texel + 0.5) * PIXEL / radius, normalize(to_star));
    return color * select(select(1.0, 0.62, side < -0.1), 0.34, side < -0.5);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let p = in.uv * chart.size;
    let pixel = chart.size.y / in.size.y;
    let middle = chart.size * 0.5;
    var out = vec4(0.0);

    // What's on each orbit covers the lines, so they're left out there.
    var clear = 1.0;
    for (var i = 0u; i < chart.orbits; i++) {
        clear *= 1.0 - cover(distance(p, chart.disc[i].xy) - chart.disc[i].z, pixel);
    }
    for (var i = 0u; i < chart.orbits; i++) {
        let here = chart.orbit[i].z == HERE;
        let line = cover(from_ellipse(p - middle, chart.orbit[i].xy) - LINE * 0.5, pixel);
        out = over(out, select(chart.line.rgb, chart.here.rgb, here), line * clear);
    }

    // The star, and a thin ring round it.
    let from_star = distance(p, middle);
    out = over(out, chart.star.rgb, cover(from_star - chart.star_radius, pixel));
    let ring = cover(abs(from_star - chart.star_radius * 1.4) - 0.75, pixel);
    out = over(out, chart.star.rgb, ring * 0.35);

    for (var i = 0u; i < chart.orbits; i++) {
        let off = p - chart.disc[i].xy;
        let radius = chart.disc[i].z;
        let away = length(off);
        if away > radius + LINE {
            continue;
        }
        let edge = cover(abs(away - radius + LINE * 0.5) - LINE * 0.5, pixel);
        if chart.orbit[i].z == NO_PLANET {
            // A dashed ring: whole dashes round it.
            let dashes = max(6.0, round(6.2832 * radius / DASH));
            let round_it = fract((atan2(off.y, off.x) / 6.2832 + 0.5) * dashes);
            out = over(out, chart.unknown.rgb, edge * step(round_it, 0.6));
            continue;
        }
        let color = planet(i, off, radius, middle - chart.disc[i].xy);
        out = over(out, color, cover(away - radius, pixel));
        let rim = select(chart.unknown.rgb, chart.here.rgb, chart.orbit[i].z == HERE);
        out = over(out, rim, edge);
    }

    for (var i = 0u; i < MOONS; i++) {
        let moon = chart.moon[i];
        if moon.z > 0.0 {
            out = over(out, chart.moon_color[i].rgb, cover(distance(p, moon.xy) - moon.z, pixel));
        }
    }
    return vec4(out.rgb / max(out.a, 1e-4), out.a);
}
