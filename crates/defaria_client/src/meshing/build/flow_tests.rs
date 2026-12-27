//! Fluid faces' flow in the mesh (see `meshing::scroll`): which faces flow,
//! which way, and that neighbouring faces agree where they meet.

use bevy::{mesh::VertexAttributeValues, platform::collections::HashMap, prelude::*};

use super::decoded::{ATTRIBUTE_FACE, ATTRIBUTE_LIGHT, BACK_FACE, FLOWING, TEXTURE_BITS, WRAPPED};
use super::{ATTRIBUTE_FLOW, Neighborhood, OPEN_SKY};
use defaria_core::{
    content::{BlockState, FULL_FLUID, block, fixture},
    light::{ChunkLight, Light},
    world::{CHUNK_SIZE, Chunk, FLUID_STEPS, VoxelFluid, filled, fluid_step},
};

/// One fluid face of a mesh (its front), as drawn.
#[derive(Debug, Clone)]
struct Face {
    normal: Vec3,
    /// Its layer's flags: [`WRAPPED`], [`FLOWING`].
    flags: u32,
    positions: Vec<Vec3>,
    uvs: Vec<Vec2>,
    flows: Vec<Vec2>,
}

impl Face {
    fn flowing(&self) -> bool {
        self.flags & FLOWING != 0
    }

    /// The flow at its middle: what the shader blends to there.
    fn mean(&self) -> Vec2 {
        self.flows.iter().sum::<Vec2>() / self.flows.len() as f32
    }
}

/// A chunk's neighbourhood from `voxel` by world position, for the chunk
/// at `chunk` (in chunks). A voxel is a block or a fluid by name, with the
/// step its fluid is drawn at and the amount of it; `block+fluid` is the
/// block waterlogged with the fluid.
fn neighborhood(
    chunk: IVec3,
    voxel: &impl Fn(IVec3) -> Option<(&'static str, u16, u16)>,
) -> Neighborhood {
    let origin = chunk * CHUNK_SIZE as i32;
    Neighborhood::with_steps(|pos| {
        let Some((name, step, amount)) = voxel(origin + pos) else {
            return (BlockState::AIR, OPEN_SKY, (None, 0));
        };
        let (own, fluid) = match name.split_once('+') {
            Some((own, fluid)) => (block(own), Some(block(fluid))),
            None if fixture().state(block(name)).is_fluid() => (BlockState::AIR, Some(block(name))),
            None => (block(name), None),
        };
        let fluid = fluid.map(|kind| VoxelFluid { kind, amount });
        (
            own,
            OPEN_SKY,
            (fluid, if fluid.is_some() { step } else { 0 }),
        )
    })
}

/// The fluid faces of the meshes of the chunk at `chunk`, with positions in
/// the world.
fn fluid_faces(
    chunk: IVec3,
    voxel: &impl Fn(IVec3) -> Option<(&'static str, u16, u16)>,
) -> Vec<Face> {
    fluid_sides(chunk, voxel, false)
}

/// The fluid faces of the meshes of the chunk at `chunk`, fronts or their
/// backs.
fn fluid_sides(
    chunk: IVec3,
    voxel: &impl Fn(IVec3) -> Option<(&'static str, u16, u16)>,
    backs: bool,
) -> Vec<Face> {
    drawn_fluid(chunk, neighborhood(chunk, voxel), backs)
}

/// The fluid faces of the meshes of `neighborhood`, the chunk at `chunk`'s.
fn drawn_fluid(chunk: IVec3, neighborhood: Neighborhood, backs: bool) -> Vec<Face> {
    let meshes = neighborhood.meshes(fixture());
    let fluid_textures: Vec<u32> = ["water", "lava"]
        .iter()
        .flat_map(|name| fixture().state(block(name)).faces.iter().map(|f| f.layer))
        .collect();
    let origin = (chunk * CHUNK_SIZE as i32).as_vec3();
    let mut out = Vec::new();
    for mesh in [&meshes.opaque, &meshes.translucent] {
        let (
            Some(VertexAttributeValues::Float32x3(positions)),
            Some(VertexAttributeValues::Float32x3(normals)),
            Some(VertexAttributeValues::Float32x2(uvs)),
            Some(VertexAttributeValues::Uint32x2(layers)),
            Some(VertexAttributeValues::Snorm16x2(flows)),
        ) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.attribute(Mesh::ATTRIBUTE_UV_0),
            mesh.attribute(ATTRIBUTE_FACE),
            mesh.attribute(ATTRIBUTE_FLOW),
        )
        else {
            continue;
        };
        // A face a quad.
        for first in (0..positions.len()).step_by(4) {
            let layer = layers[first][0];
            if (layer & BACK_FACE != 0) != backs
                || !fluid_textures.contains(&(layer & TEXTURE_BITS))
            {
                continue;
            }
            let quad = first..first + 4;
            out.push(Face {
                normal: Vec3::from(normals[first]),
                flags: layer & !TEXTURE_BITS,
                positions: quad
                    .clone()
                    .map(|i| origin + Vec3::from(positions[i]))
                    .collect(),
                uvs: quad.clone().map(|i| Vec2::from(uvs[i])).collect(),
                flows: quad
                    .map(|i| Vec2::from(flows[i].map(|v| v as f32 / i16::MAX as f32)))
                    .collect(),
            });
        }
    }
    out
}

const FLOOR: i32 = 3;
const A: IVec3 = IVec3::new(4, FLOOR + 1, 4);
const B: IVec3 = IVec3::new(5, FLOOR + 1, 4);

/// Fluid on a floor of stone, each `(position, fluid, drawn step,
/// amount)`; a voxel lookup for [`fluid_faces`].
fn on_stone(
    fluid: Vec<(IVec3, &'static str, u16, u16)>,
) -> impl Fn(IVec3) -> Option<(&'static str, u16, u16)> {
    move |pos| {
        if pos.y == FLOOR && (-4..12).contains(&pos.x) && (-4..12).contains(&pos.z) {
            return Some(("stone", FLUID_STEPS, FULL_FLUID));
        }
        fluid
            .iter()
            .find(|(p, ..)| *p == pos)
            .map(|&(_, name, step, amount)| (name, step, amount))
    }
}

/// Water at these positions and amounts, each drawn at its own height.
fn water(voxels: &[(IVec3, u16)]) -> Vec<(IVec3, &'static str, u16, u16)> {
    voxels
        .iter()
        .map(|&(pos, amount)| (pos, "water", fluid_step(amount), amount))
        .collect()
}

fn faces(fluid: Vec<(IVec3, &'static str, u16, u16)>) -> Vec<Face> {
    fluid_faces(IVec3::ZERO, &on_stone(fluid))
}

fn still(faces: &[Face]) -> bool {
    !faces.is_empty()
        && faces
            .iter()
            .all(|face| !face.flowing() && face.flows.iter().all(|f| *f == Vec2::ZERO))
}

fn top_flows(faces: &[Face]) -> bool {
    faces
        .iter()
        .any(|face| face.normal == Vec3::Y && face.flowing())
}

/// A level pool doesn't flow anywhere, and its faces' texture
/// coordinates come from the world.
#[test]
fn a_level_pool_is_still() {
    let faces = faces(water(&[(A, FULL_FLUID), (B, FULL_FLUID)]));
    assert!(still(&faces), "{faces:?}");
    assert!(faces.iter().all(|face| face.flags & WRAPPED != 0));
}

/// Water next to lower water flows toward it: the tops' flow points that
/// way (u runs along +X on a top).
#[test]
fn water_flows_toward_lower_water() {
    let faces = faces(water(&[(A, FULL_FLUID), (B, FULL_FLUID / 2)]));
    let tops: Vec<&Face> = faces.iter().filter(|f| f.normal == Vec3::Y).collect();
    assert_eq!(tops.len(), 2);
    for top in tops {
        assert!(top.flowing());
        let mean = top.mean();
        assert!(mean.x > 0.3 && mean.y.abs() < 1e-3, "{mean}");
    }
}

/// A top runs down the slope it's drawn at: with lower water beside it on
/// two sides and diagonally, it flows diagonally.
#[test]
fn a_top_runs_down_its_slope() {
    let half = FULL_FLUID / 2;
    let faces = faces(water(&[
        (A, FULL_FLUID),
        (A + IVec3::X, half),
        (A + IVec3::Z, half),
        (A + IVec3::new(1, 0, 1), half),
    ]));
    let top = faces
        .iter()
        .find(|f| f.normal == Vec3::Y && f.positions.iter().all(|p| p.x <= 5.0 && p.z <= 5.0))
        .unwrap();
    let mean = top.mean();
    assert!(mean.x > 0.1 && (mean.x - mean.y).abs() < 1e-3, "{mean}");
}

/// Water over air falls: its sides flow straight down (+v).
#[test]
fn falling_water_flows_down_its_sides() {
    let faces = fluid_faces(IVec3::ZERO, &|pos| {
        (pos == A + IVec3::Y * 4).then_some(("water", FLUID_STEPS, FULL_FLUID))
    });
    let sides: Vec<&Face> = faces.iter().filter(|f| f.normal.y == 0.0).collect();
    assert_eq!(sides.len(), 4);
    for side in sides {
        assert!(side.flowing());
        for flow in &side.flows {
            assert!(flow.distance(Vec2::Y) < 1e-3, "{flow}");
        }
    }
}

/// Whether fluid flows goes by how much it holds, as the flow solver
/// does, not by the heights drawn, which are sticky: a settled pool can be
/// drawn a step or two uneven for good, and a sheet still spreading can
/// be drawn level.
#[test]
fn flow_goes_by_amounts_not_drawn_heights() {
    let pair = |fluid, a: (u16, u16), b: (u16, u16)| {
        faces(vec![(A, fluid, a.0, a.1), (B, fluid, b.0, b.1)])
    };
    // Settled water, the same amount drawn a step apart.
    assert!(still(&pair("water", (8, 460), (7, 460))));
    // Settled lava: less than its ripple (50) apart, drawn two steps apart.
    assert!(still(&pair("lava", (9, 540), (7, 500))));
    // A thin sheet spreading: drawn level, a few dozen units apart.
    assert!(top_flows(&pair("water", (2, 100), (2, 70))));
    // Lava a ripple apart flows.
    assert!(top_flows(&pair("lava", (9, 560), (9, 505))));
    // Where flow stops: water's ripple is only 2 units, but flow can leave
    // neighbours up to an eighth's worth (8) apart; lava stops under its
    // ripple, 50.
    assert!(still(&pair("water", (8, 467), (8, 460))));
    assert!(top_flows(&pair("water", (8, 468), (8, 460))));
    assert!(still(&pair("lava", (9, 549), (9, 500))));
}

/// Fluid on full fluid of its own is a deep pool, not a fall; on fluid of
/// its own with room it falls; on a different fluid it rests.
#[test]
fn only_room_below_makes_a_fall() {
    let up = A + IVec3::Y;
    let sides = |lower: (&'static str, u16), upper: &'static str| -> Vec<Face> {
        faces(vec![
            (A, lower.0, fluid_step(lower.1), lower.1),
            (up, upper, FLUID_STEPS, FULL_FLUID),
        ])
        .into_iter()
        .filter(|f| f.normal.y == 0.0)
        .collect()
    };
    assert!(still(&sides(("water", FULL_FLUID), "water")));
    let falling = sides(("water", FULL_FLUID / 2), "water");
    // The upper voxel's sides flow down; so do the lower's, toward the
    // fall above them, fading to still at their bottom.
    let flowing: Vec<&Vec2> = falling
        .iter()
        .flat_map(|f| &f.flows)
        .filter(|f| f.length() > 1e-3)
        .collect();
    assert!(flowing.len() >= 8, "{falling:?}");
    assert!(
        flowing.iter().all(|f| f.normalize().y > 0.999),
        "{flowing:?}"
    );
    assert!(still(&sides(("water", FULL_FLUID), "lava")));
}

/// Every vertex where faces facing the same way meet has one flow and one
/// texture position (within a whole block), whichever face it's part of:
/// the flow runs on from tile to tile without a seam.
fn assert_seamless(faces: &[Face]) {
    let mut seen: Vec<(Vec3, Vec3, Vec2, Vec2)> = Vec::new();
    let mut shared = 0;
    for face in faces {
        for ((&pos, &uv), &flow) in face.positions.iter().zip(&face.uvs).zip(&face.flows) {
            let uv = uv - uv.floor();
            match seen
                .iter()
                .find(|(n, p, ..)| *n == face.normal && p.distance(pos) < 1e-4)
            {
                Some(&(_, _, other_uv, other_flow)) => {
                    shared += 1;
                    assert!(
                        flow.distance(other_flow) < 1e-3,
                        "{pos} facing {}: {flow} vs {other_flow}",
                        face.normal
                    );
                    let gap = (uv - other_uv).abs();
                    assert!(
                        gap.cmplt(Vec2::splat(1e-4)).all()
                            || gap.cmpgt(Vec2::splat(1.0 - 1e-4)).any(),
                        "{pos}: texture at {uv} vs {other_uv}"
                    );
                }
                None => seen.push((face.normal, pos, uv, flow)),
            }
        }
    }
    assert!(shared > 0, "no faces met");
}

/// A sheet of water spreading out from a pile: every top flows outward,
/// each its own way, and they agree wherever they meet.
#[test]
fn spreading_water_flows_seamlessly() {
    let mut voxels = Vec::new();
    for x in 2..9 {
        for z in 2..9 {
            let distance = (x - 5i32).abs().max((z - 5i32).abs()) as u16;
            let amount = FULL_FLUID - distance * 250;
            voxels.push((IVec3::new(x, FLOOR + 1, z), amount.max(60)));
        }
    }
    // A column falling onto the middle.
    voxels.push((IVec3::new(5, FLOOR + 2, 5), FULL_FLUID / 2));
    voxels.push((IVec3::new(5, FLOOR + 3, 5), FULL_FLUID / 2));
    let faces = faces(water(&voxels));
    let tops: Vec<&Face> = faces
        .iter()
        .filter(|f| f.normal == Vec3::Y && f.flowing())
        .collect();
    assert!(tops.len() > 20, "{}", tops.len());
    // The flow runs outward from the middle, every way.
    let outward = tops
        .iter()
        .filter(|top| {
            let middle = top.positions.iter().sum::<Vec3>() / 4.0;
            let away = (middle.xz() - Vec2::splat(5.5)).normalize_or_zero();
            top.mean().dot(away) > 0.0
        })
        .count();
    assert!(
        outward * 10 >= tops.len() * 9,
        "{outward} of {}",
        tops.len()
    );
    assert_seamless(&faces);
}

/// Two chunks agree on the faces along the edge between them, though each
/// sees only so far past it: the corners there average voxels from both.
#[test]
fn chunks_agree_along_their_edge() {
    let edge = CHUNK_SIZE as i32;
    let voxel = move |pos: IVec3| {
        let ground =
            pos.y == FLOOR && (edge - 6..edge + 6).contains(&pos.x) && (0..8).contains(&pos.z);
        if ground {
            return Some(("stone", FLUID_STEPS, FULL_FLUID));
        }
        // A slope down toward +X across the edge, and along Z.
        let water =
            pos.y == FLOOR + 1 && (edge - 5..edge + 5).contains(&pos.x) && (1..7).contains(&pos.z);
        water.then(|| {
            let amount = (FULL_FLUID as i32 - (pos.x - edge + 5) * 80 - pos.z * 15) as u16;
            ("water", fluid_step(amount), amount)
        })
    };
    let mut faces = fluid_faces(IVec3::ZERO, &voxel);
    faces.extend(fluid_faces(IVec3::X, &voxel));
    assert!(faces.iter().filter(|f| f.flowing()).count() > 10);
    assert_seamless(&faces);
}

/// Water in a waterlogged slab is the same fluid to the flow as the water
/// around it: flowing across a slab, the slab's water flows too, and the
/// faces meet without a seam; a still pond around a slab stays still.
#[test]
fn flow_runs_on_through_waterlogged_blocks() {
    // Water stepping down along +X: full, a slab's half of the voxel
    // three quarters full (its level, 875, between its neighbours'), then
    // three quarters of a block.
    let room = FULL_FLUID / 2;
    let in_slab = room * 3 / 4;
    let row = |amounts: [u16; 3]| {
        let mut voxels = Vec::new();
        for z in 3..6 {
            let at = |x| IVec3::new(x, FLOOR + 1, z);
            voxels.push((at(3), "water", fluid_step(amounts[0]), amounts[0]));
            let slab = fluid_step(filled(amounts[1], room));
            voxels.push((at(4), "slab(stone)+water", slab, amounts[1]));
            voxels.push((at(5), "water", fluid_step(amounts[2]), amounts[2]));
        }
        faces(voxels)
    };
    let flowing = row([FULL_FLUID, in_slab, FULL_FLUID * 3 / 4]);
    let slab_top = flowing
        .iter()
        .find(|f| {
            f.normal == Vec3::Y
                && f.positions
                    .iter()
                    .all(|p| (4.0..=5.0).contains(&p.x) && (4.0..=5.0).contains(&p.z))
        })
        .expect("the slab's water has a top");
    assert!(slab_top.flowing(), "{slab_top:?}");
    assert!(slab_top.mean().x > 0.1, "{}", slab_top.mean());
    assert_seamless(&flowing);
    // Level: the slab's half full is as high as full water beside it.
    assert!(still(&row([FULL_FLUID, room, FULL_FLUID])));
}

/// A fluid face's back flows as its front does, corner by corner: seen
/// from under the water, the surface moves the same way.
#[test]
fn backs_flow_as_their_fronts() {
    // A slope down toward +X and along Z, so the flow differs from corner
    // to corner.
    let voxel = |pos: IVec3| {
        if pos.y == FLOOR && (0..8).contains(&pos.x) && (0..8).contains(&pos.z) {
            return Some(("stone", FLUID_STEPS, FULL_FLUID));
        }
        let water = pos.y == FLOOR + 1 && (1..7).contains(&pos.x) && (1..7).contains(&pos.z);
        water.then(|| {
            let amount = (FULL_FLUID as i32 - pos.x * 80 - pos.z * 15) as u16;
            ("water", fluid_step(amount), amount)
        })
    };
    let fronts = fluid_sides(IVec3::ZERO, &voxel, false);
    let backs = fluid_sides(IVec3::ZERO, &voxel, true);
    assert_eq!(backs.len(), fronts.len(), "water is double-sided");
    let mut flowing = 0;
    for back in &backs {
        let front = fronts
            .iter()
            .find(|f| {
                f.normal == -back.normal && back.positions.iter().all(|p| f.positions.contains(p))
            })
            .expect("each back has its front");
        for (pos, flow) in back.positions.iter().zip(&back.flows) {
            let at = front.positions.iter().position(|p| p == pos).unwrap();
            assert_eq!(*flow, front.flows[at], "at {pos}");
        }
        flowing += back.flowing() as usize;
    }
    assert!(flowing > 0, "something flows");
}

/// A cliff at x < 4 under a ledge at y = 10, and `fluid` 4 sixteenths deep
/// going over it, two wide, to a pool on the floor.
fn cliff(fluid: &'static str) -> impl Fn(IVec3) -> Option<(&'static str, u16, u16)> {
    let quarter = FULL_FLUID / 4;
    move |pos| {
        let ground = pos.y <= FLOOR || pos.x < 4 && pos.y < 10;
        let near = (-3..12).contains(&pos.x) && (-3..12).contains(&pos.z);
        let wet = (4..6).contains(&pos.z);
        match pos.x {
            _ if near && ground => Some(("stone", FLUID_STEPS, FULL_FLUID)),
            0..=3 if wet && pos.y == 10 => Some((fluid, 4, quarter)),
            4 if wet && (FLOOR + 2..=10).contains(&pos.y) => Some((fluid, 4, quarter)),
            4..=6 if (3..7).contains(&pos.z) && pos.y == FLOOR + 1 => Some((fluid, 4, quarter)),
            _ => None,
        }
    }
}

/// Fluid falling over a ledge is drawn as a sheet against the cliff, as
/// thick as what falls and as wide as the ledge, flowing straight down, down
/// to the pool it lands in, which stays level.
#[test]
fn a_fall_is_drawn_as_a_sheet() {
    let faces = fluid_faces(IVec3::ZERO, &cliff("water"));
    let falling: Vec<&Face> = faces
        .iter()
        .filter(|f| f.normal.y == 0.0 && f.positions.iter().all(|p| p.x >= 4.0))
        .filter(|f| f.positions.iter().any(|p| p.y >= FLOOR as f32 + 2.0))
        .collect();
    assert!(!falling.is_empty());
    for face in &falling {
        for p in &face.positions {
            assert!((4.0..=4.25).contains(&p.x), "{face:?}");
            assert!((4.0..=6.0).contains(&p.z), "{face:?}");
        }
        assert!(face.flows.iter().all(|f| f.distance(Vec2::Y) < 1e-3));
    }
    // Its front, whole: two wide, and from the pool up to where it dips
    // over the ledge.
    let front = falling.iter().filter(|f| f.normal == Vec3::X);
    let area: f32 = front
        .map(|f| f.positions[0].distance(f.positions[1]) * f.positions[1].distance(f.positions[2]))
        .sum();
    let height = 10.125 - (FLOOR as f32 + 1.25);
    assert!(
        (area - 2.0 * height).abs() < 0.2,
        "{area}, not {height} by 2"
    );
    // The pool under it is flat, and none of it is missing.
    let pool = faces
        .iter()
        .filter(|f| f.normal == Vec3::Y && f.positions.iter().all(|p| p.y == FLOOR as f32 + 1.25));
    assert_eq!(pool.count(), 12);
}

/// Looks at the fluid of `voxel`'s world, between `low` and `high`, along
/// many lines from outside it: the first of its faces each meets, if no
/// block is before it, is one it sees the front of. Seeing a back means
/// there's a gap it came in by.
fn assert_closed(
    name: &str,
    voxel: &impl Fn(IVec3) -> Option<(&'static str, u16, u16)>,
    (low, high): (IVec3, IVec3),
) {
    let size = IVec3::splat(CHUNK_SIZE as i32);
    let chunk_at = |coord: IVec3| {
        let mut chunk = Chunk::default();
        for (x, y, z) in Chunk::positions() {
            let local = IVec3::new(x as i32, y as i32, z as i32);
            match voxel(coord * size + local) {
                Some((fluid @ ("water" | "lava"), step, _)) => {
                    // The amount that's drawn at this step.
                    let amount = step * (FULL_FLUID / FLUID_STEPS) + 1;
                    let fluid = VoxelFluid::of(block(fluid), amount.min(FULL_FLUID));
                    chunk.set_fluid_at(local, fluid, FULL_FLUID);
                    assert_eq!(chunk.fluid_step_at(local), step, "{name}: at {local}");
                }
                Some((name, ..)) => chunk.set(x, y, z, block(name)),
                None => {}
            }
        }
        chunk
    };
    let (first, last) = (low.div_euclid(size), high.div_euclid(size));
    let mut chunks = HashMap::new();
    for x in first.x - 1..=last.x + 1 {
        for y in first.y - 1..=last.y + 1 {
            for z in first.z - 1..=last.z + 1 {
                let coord = IVec3::new(x, y, z);
                chunks.insert(coord, chunk_at(coord));
            }
        }
    }
    let light = ChunkLight::default();
    let mut faces = Vec::new();
    for &coord in chunks.keys() {
        let at = |offset: IVec3| Some((chunks.get(&(coord + offset))?, &light));
        let mut neighborhood = Neighborhood::gather(at);
        neighborhood.gather_falls(fixture(), at);
        faces.extend(drawn_fluid(coord, neighborhood, false));
    }
    assert!(!faces.is_empty());

    // Where along the line each triangle is met, and whether from its front.
    let triangles: Vec<_> = faces
        .iter()
        .flat_map(|face| [[0, 1, 2], [0, 2, 3]].map(|at| (face, at.map(|i| face.positions[i]))))
        .collect();
    let meets = |from: Vec3, along: Vec3, face: &Face, [a, b, c]: [Vec3; 3]| {
        let mut normal = (b - a).cross(c - a);
        if normal.dot(face.normal) < 0.0 {
            normal = -normal;
        }
        let toward = along.dot(normal);
        if toward.abs() < 1e-7 {
            return None;
        }
        let distance = (a - from).dot(normal) / toward;
        let at = from + along * distance;
        let sides = [(a, b), (b, c), (c, a)].map(|(p, q)| (q - p).cross(at - p).dot(normal));
        let inside = sides.iter().all(|&s| s >= 0.0) || sides.iter().all(|&s| s <= 0.0);
        (distance > 0.0 && inside).then_some((distance, toward < 0.0))
    };
    let mut blocks = Vec::new();
    for x in low.x - 1..=high.x + 1 {
        for y in low.y - 1..=high.y + 1 {
            for z in low.z - 1..=high.z + 1 {
                let pos = IVec3::new(x, y, z);
                if voxel(pos).is_some_and(|(name, ..)| name == "stone") {
                    blocks.push(pos.as_vec3());
                }
            }
        }
    }
    let mut seed = 1u32;
    let mut random = || {
        // xorshift: the same lines every run.
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let mut seen = 0;
    for _ in 0..6000 {
        let to = low.as_vec3()
            + (high - low + IVec3::ONE).as_vec3()
                * Vec3::from_array(std::array::from_fn(|_| random()));
        let away = Vec3::from_array(std::array::from_fn(|_| random() * 2.0 - 1.0));
        let Some(along) = away.try_normalize() else {
            continue;
        };
        let from = to - along * 60.0;
        let first = triangles
            .iter()
            .filter_map(|&(face, corners)| Some((meets(from, along, face, corners)?, face)))
            .min_by(|a, b| a.0.0.total_cmp(&b.0.0));
        let Some(((distance, front), face)) = first else {
            continue;
        };
        let blocked = blocks.iter().any(|&low| {
            let (a, b) = ((low - from) / along, (low + 1.0 - from) / along);
            let (into, out) = (a.min(b).max_element(), a.max(b).min_element());
            into < out && into < distance
        });
        if blocked {
            continue;
        }
        seen += 1;
        let at = from + along * distance;
        assert!(
            front,
            "{name}: along {along} it sees the back, at {at}, of {face:?}"
        );
    }
    assert!(seen > 300, "{name}: only {seen} lines met it");
}

/// Falls are closed all round, whatever they come over, pass and land in,
/// and however much falls from voxel to voxel; and where chunks meet.
#[test]
fn falls_have_no_gaps() {
    type Voxel = Option<(&'static str, u16, u16)>;
    const STONE: Voxel = Some(("stone", FLUID_STEPS, FULL_FLUID));
    fn water(step: u16) -> Voxel {
        Some(("water", step, 0))
    }
    // How much falls differs from voxel to voxel, as in play.
    fn lumps(pos: IVec3) -> u16 {
        2 + (pos.x * 3 + pos.y * 5 + pos.z * 7).rem_euclid(6) as u16
    }
    let bounds = (IVec3::new(-3, 0, -3), IVec3::new(5, 12, 6));
    let around = |pos: IVec3| pos.cmpge(bounds.0).all() && pos.cmple(bounds.1).all();

    // Off a ledge three wide, into a wider pool.
    let ledge = |pos: IVec3| match pos.x {
        _ if !around(pos) => None,
        _ if pos.y == 0 => STONE,
        ..0 if pos.y < 10 => STONE,
        ..0 if pos.y == 10 && (0..3).contains(&pos.z) => water(5),
        0 if (2..=10).contains(&pos.y) && (0..3).contains(&pos.z) => water(lumps(pos)),
        0..4 if pos.y == 1 && (-2..5).contains(&pos.z) => water(6),
        _ => None,
    };
    assert_closed("a ledge", &ledge, bounds);
    // The same across chunks' sides and tops, whichever way it faces.
    for (turn, name) in ["+X", "-X", "+Z", "-Z"].into_iter().enumerate() {
        let to = IVec3::new(-1, 9, 14);
        let turned = |pos: IVec3| {
            let at = pos - to;
            ledge(match turn {
                0 => at,
                1 => IVec3::new(-at.x, at.y, at.z),
                2 => IVec3::new(at.z, at.y, at.x),
                _ => IVec3::new(-at.z, at.y, at.x),
            })
        };
        let near = (to - IVec3::new(6, 0, 6), to + IVec3::new(6, 12, 6));
        assert_closed(name, &turned, near);
    }
    // Over the higher ledge down past a lower one, from another side, and
    // past more water beside it.
    let lower = |pos: IVec3| match (pos.x, pos.z) {
        _ if !around(pos) => None,
        _ if pos.y == 0 => STONE,
        (..0, _) if pos.y < 10 => STONE,
        (..0, 0 | 1) if pos.y == 10 => water(4),
        (_, ..0) if pos.y < 5 => STONE,
        (0 | 1, -2..0) if pos.y == 5 => water(6),
        (0, 0 | 1) if (2..=10).contains(&pos.y) => water(4),
        (1, 0) if (2..=5).contains(&pos.y) => water(lumps(pos)),
        (0..4, 0..4) if pos.y == 1 => water(5),
        _ => None,
    };
    assert_closed("a lower ledge", &lower, bounds);
    // Over one side and past a ledge on the other, with one beside it that
    // comes only over the lower ledge.
    let across = |pos: IVec3| match (pos.x, pos.z) {
        _ if !around(pos) || !(0..2).contains(&pos.z) => None,
        _ if pos.y == 0 => STONE,
        (..0, _) if pos.y < 10 => STONE,
        (..0, 0) if pos.y == 10 => water(4),
        (1.., _) if pos.y < 5 => STONE,
        (1.., _) if pos.y == 5 => water(8),
        (0, 0) if (1..=10).contains(&pos.y) => water(lumps(pos)),
        (0, 1) if (1..=5).contains(&pos.y) => water(2),
        _ => None,
    };
    assert_closed("joined from across", &across, bounds);
    // Past water on a ledge it's against, further down.
    let past = |pos: IVec3| match pos.x {
        _ if !around(pos) || !(0..2).contains(&pos.z) => None,
        ..0 if pos.y < 5 => STONE,
        ..0 if pos.y == 5 => water(4),
        ..0 if pos.y == 9 => STONE,
        ..0 if pos.y == 10 => water(4),
        0 if (0..=10).contains(&pos.y) => water(lumps(pos)),
        _ => None,
    };
    assert_closed("a ledge it passes", &past, bounds);
    // Down a stair of steps a voxel long, between nothing.
    let stair = |pos: IVec3| {
        let step = 9 - 2 * pos.z;
        match pos.x {
            _ if !around(pos) || !(0..4).contains(&pos.z) => None,
            0 | 1 if pos.y < step => STONE,
            0 | 1 if pos.y <= step + 2 => water(4),
            _ => None,
        }
    };
    assert_closed("a stair", &stair, bounds);
    // Columns beside each other, and round a bend, with nothing to keep to.
    let columns = |pos: IVec3| match (pos.x, pos.z) {
        _ if !around(pos) => None,
        _ if pos.y == 0 => STONE,
        (0, 0) | (0, 1) | (1, 1) if pos.y > 1 => water(lumps(pos)),
        (-1..4, -1..4) if pos.y == 1 => water(5),
        _ => None,
    };
    assert_closed("columns", &columns, (bounds.0, bounds.1.with_y(11)));
}

/// A fall of opaque fluid leaves most of its voxels open, though the world
/// keeps them dark: the pool where it lands is lit as beside it.
#[test]
fn a_pool_is_lit_under_an_opaque_fall() {
    let falls = cliff("lava");
    let scene = Neighborhood::with_steps(|pos| match falls(pos) {
        Some(("lava", step, amount)) => {
            let lava = VoxelFluid::of(block("lava"), amount);
            (BlockState::AIR, Light::new(0, [0; 3]), (lava, step))
        }
        Some((name, ..)) => (block(name), Light::new(0, [0; 3]), (None, 0)),
        None => (BlockState::AIR, OPEN_SKY, (None, 0)),
    });
    let mesh = scene.meshes(fixture()).opaque;
    let (
        Some(VertexAttributeValues::Float32x3(positions)),
        Some(VertexAttributeValues::Float32x3(normals)),
        Some(VertexAttributeValues::Uint32x4(lights)),
    ) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
        mesh.attribute(ATTRIBUTE_LIGHT),
    )
    else {
        panic!("a mesh with light");
    };
    let mut seen = 0;
    for ((p, normal), light) in positions.iter().zip(normals).zip(lights) {
        if p[1] == FLOOR as f32 + 1.25 && Vec3::from(*normal) == Vec3::Y {
            seen += 1;
            let sky = light.map(|corner| corner & 0xFF);
            assert_eq!(sky, [255; 4], "at {p:?}");
        }
    }
    assert!(seen >= 48, "the pool shows");
}

/// A sheet beside one that begins further down, over a lower ledge (as on
/// steps), is closed down to where that one begins.
#[test]
fn a_fall_is_closed_beside_a_lower_one() {
    let quarter = FULL_FLUID / 4;
    let faces = fluid_faces(IVec3::ZERO, &|pos| {
        let ledge = match pos.z {
            4 => 10,
            5 => 7,
            _ => 0,
        };
        match pos.x {
            0..=3 if pos.y < ledge => Some(("stone", FLUID_STEPS, FULL_FLUID)),
            0..=3 if pos.y == ledge => Some(("water", 4, quarter)),
            4 if pos.y <= ledge => Some(("water", 4, quarter)),
            _ => None,
        }
    });
    for y in [7, 8, 9] {
        let end = faces.iter().any(|f| {
            let on = |p: &Vec3| p.z == 5.0 && p.x >= 4.0;
            let (low, high) = (y as f32, y as f32 + 1.0);
            f.normal == Vec3::Z
                && f.positions.iter().all(on)
                && f.positions.iter().any(|p| p.y == low)
                && f.positions.iter().any(|p| p.y == high)
        });
        assert!(end, "at y {y}");
    }
}

/// What's beside a fall thinner than its voxel shows past it: leaves'
/// side, which standing lava hides.
#[test]
fn blocks_show_past_a_fall() {
    let leaves = IVec3::new(5, 7, 4);
    let falls = cliff("lava");
    let scene = |fluid: u16| {
        neighborhood(IVec3::ZERO, &|pos| match falls(pos) {
            _ if pos == leaves => Some(("leaves", FLUID_STEPS, FULL_FLUID)),
            Some(("lava", ..)) if pos.x == 4 && pos.y > FLOOR + 1 => {
                Some(("lava", fluid, FULL_FLUID / FLUID_STEPS * fluid))
            }
            there => there,
        })
    };
    let shown = |n: Neighborhood| {
        let mesh = n.meshes(fixture()).cutout;
        mesh.count_vertices() / 4
    };
    assert_eq!(shown(scene(4)), 6, "beside a thin fall");
    assert_eq!(shown(scene(FLUID_STEPS)), 5, "beside standing lava");
}

/// A fall that began chunks above keeps to the side it came over in every
/// chunk it goes through, and they meet where the chunks do.
#[test]
fn a_tall_fall_is_one_sheet_through_the_chunks() {
    let size = CHUNK_SIZE as i32;
    let ledge = 3 * size + 5;
    let coords = (-1..=1).flat_map(|x| (-1..=4).map(move |y| IVec3::new(x, y, 0)));
    let chunks: HashMap<IVec3, Chunk> = coords
        .map(|coord| {
            let mut chunk = Chunk::default();
            for (x, y, z) in Chunk::positions() {
                let local = IVec3::new(x as i32, y as i32, z as i32);
                let pos = coord * size + local;
                if pos.x < 0 && pos.y == ledge - 1 {
                    chunk.set(x, y, z, block("stone"));
                }
                // Over a thin ledge, with nothing behind it on the way down.
                let over = (-3..0).contains(&pos.x) && pos.y == ledge;
                if pos.z == 8 && (over || pos.x == 0 && pos.y <= ledge) {
                    let water = VoxelFluid::of(block("water"), FULL_FLUID / 4);
                    chunk.set_fluid_at(local, water, FULL_FLUID);
                }
            }
            (coord, chunk)
        })
        .collect();
    let light = ChunkLight::default();
    for y in 0..3 {
        let at = |offset: IVec3| Some((chunks.get(&(IVec3::Y * y + offset))?, &light));
        let mut n = Neighborhood::gather(at);
        n.gather_falls(fixture(), at);
        n.find_falls(fixture());
        for y in -1..=size {
            let fall = n.falls[&IVec3::new(0, y, 8)];
            assert!(fall.has_sheet(0), "at {y}: {fall:?}");
            assert_eq!(fall.amount, 0.25);
        }
    }
}
