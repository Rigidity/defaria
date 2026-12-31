use super::decoded::{ATTRIBUTE_CORNER, ATTRIBUTE_FACE, ATTRIBUTE_LIGHT, BACK_FACE, TEXTURE_BITS};
use super::*;
use bevy::mesh::{MeshVertexAttribute, VertexAttributeValues};
use defaria_core::{
    content::{
        Direction, FULL_FLUID, Render, block, block_with, fixture, grass, sand, slab, test_mod,
    },
    testing::test_content,
    world::{VoxelBlock, split_fluid},
};

/// A completely full chunk: stone, topped with dirt, topped with grass.
fn filled() -> Chunk {
    let mut chunk = Chunk::default();
    for (x, y, z) in Chunk::positions() {
        let state = match y {
            y if y == CHUNK_SIZE - 1 => grass(),
            y if y >= CHUNK_SIZE - 4 => block("soil"),
            _ => block("stone"),
        };
        chunk.set(x, y, z, state);
    }
    chunk
}

fn air(_: IVec3) -> BlockState {
    BlockState::AIR
}

/// Meshes `chunk` with `outside` giving the voxels around it, all in full
/// sky light.
fn chunk_mesh(chunk: &Chunk, content: &Content, outside: impl Fn(IVec3) -> BlockState) -> Mesh {
    let inside = |pos: IVec3| pos.cmpge(IVec3::ZERO).all() && pos.cmplt(IVec3::splat(16)).all();
    let neighborhood = Neighborhood::from_fn(|pos| {
        let block = if inside(pos) {
            chunk.at(pos)
        } else {
            outside(pos)
        };
        (block, OPEN_SKY)
    });
    chunk
        .halves()
        .fold(neighborhood, |n, (index, halves)| {
            n.with_halves(Chunk::position_of(index), halves)
        })
        .mesh(content)
}

fn mesh(chunk: &Chunk, outside: impl Fn(IVec3) -> BlockState) -> Mesh {
    chunk_mesh(chunk, fixture(), outside)
}

fn faces(mesh: &Mesh) -> usize {
    assert_eq!(mesh.indices().unwrap().len(), mesh.count_vertices() / 4 * 6);
    mesh.count_vertices() / 4
}

#[test]
fn lone_voxel_gets_six_faces() {
    let mut chunk = Chunk::default();
    chunk.set(5, 5, 5, block("soil"));
    assert_eq!(faces(&mesh(&chunk, air)), 6);
}

#[test]
fn faces_between_solid_voxels_are_culled() {
    let mut chunk = Chunk::default();
    chunk.set(5, 5, 5, block("soil"));
    chunk.set(6, 5, 5, block("stone"));
    assert_eq!(faces(&mesh(&chunk, air)), 10);
}

/// A slab on a block hides the block's top and its own bottom; a block
/// beside it keeps its face against the slab, whose upper half shows,
/// and the slab's side against the block is hidden.
#[test]
fn slabs_hide_only_what_they_cover() {
    let mut chunk = Chunk::default();
    chunk.set(5, 5, 5, block("stone"));
    chunk.set(5, 6, 5, block("slab(stone)"));
    assert_eq!(faces(&mesh(&chunk, air)), 5 + 5);
    chunk.set(6, 6, 5, block("stone"));
    // The new block: all 6 faces; the slab loses its east side.
    assert_eq!(faces(&mesh(&chunk, air)), 5 + 4 + 6);

    let mesh = mesh(&chunk, air);
    let positions = vec3s(&mesh, Mesh::ATTRIBUTE_POSITION);
    let top = positions
        .chunks(4)
        .find(|quad| quad.iter().all(|p| p.y == 6.5));
    assert!(top.is_some(), "the slab's top is at half height");
}

/// A stone bottom under a planks top, as one voxel.
fn double_slab() -> VoxelBlock {
    fixture()
        .combine(slab("slab(stone)", "bottom"), slab("slab(planks)", "top"))
        .unwrap()
}

/// Puts two halves in the voxel at `pos`.
fn put_halves(chunk: &mut Chunk, pos: IVec3, block: VoxelBlock) {
    let VoxelBlock::Halves(halves) = block else {
        panic!("not two halves");
    };
    chunk.set_halves_at(pos, fixture().voxel_state(block).unwrap(), halves);
}

/// Two halves in a voxel draw as one block: each side is the two halves'
/// sides with no face between them, a neighbour's face against any side is
/// hidden, and so are the halves' sides against a full neighbour.
#[test]
fn two_halves_in_a_voxel_draw_as_one_block() {
    let mut chunk = Chunk::default();
    put_halves(&mut chunk, IVec3::splat(5), double_slab());
    // Four sides of two half faces each, a top and a bottom.
    assert_eq!(faces(&mesh(&chunk, air)), 4 * 2 + 2);
    let positions = vec3s(&mesh(&chunk, air), Mesh::ATTRIBUTE_POSITION);
    assert!(
        !positions
            .chunks(4)
            .any(|quad| quad.iter().all(|p| p.y == 5.5)),
        "no face between the halves"
    );
    // Stone east of it loses its west face, and it loses both halves of
    // its east side.
    chunk.set(6, 5, 5, block("stone"));
    assert_eq!(faces(&mesh(&chunk, air)), 4 * 2 + 2 - 2 + 5);
    // Between two double slabs, nothing.
    put_halves(&mut chunk, IVec3::new(6, 5, 5), double_slab());
    assert_eq!(faces(&mesh(&chunk, air)), 2 * (4 * 2 + 2 - 2));
    // Two vertical halves the same, against stone to the south.
    let pair = fixture()
        .combine(
            slab("vertical_slab(stone)", "north"),
            slab("vertical_slab(thatch)", "south"),
        )
        .unwrap();
    let mut chunk = Chunk::default();
    put_halves(&mut chunk, IVec3::splat(5), pair);
    chunk.set(5, 5, 6, block("stone"));
    // Each half's east, west, top and bottom halves, and the north half's
    // north face; the south half's south face is hidden, as is the
    // stone's north face.
    assert_eq!(faces(&mesh(&chunk, air)), 2 * 2 + 1 + 2 * 2 + 5);
}

/// A double slab shades the corners of faces next to it as a full block
/// does.
#[test]
fn two_halves_in_a_voxel_shade_corners_like_a_block() {
    let pos = IVec3::new(5, 5, 5);
    let beside = |other: BlockState| {
        let blocks = [(pos, block("stone")), (pos + IVec3::new(1, 1, 0), other)];
        shading(
            &neighborhood(&blocks, |_| OPEN_SKY).mesh(fixture()),
            pos,
            IVec3::Y,
        )
        .occlusion
    };
    // Shading reads the voxel's state, which for two halves is the engine's.
    let double = fixture().voxel_state(double_slab()).unwrap();
    assert_eq!(beside(double), beside(block("stone")));
    assert_ne!(
        beside(slab("slab(stone)", "bottom")),
        beside(block("stone"))
    );
}

#[test]
fn filled_chunk_shows_only_its_surface() {
    let side = CHUNK_SIZE * CHUNK_SIZE;
    assert_eq!(faces(&mesh(&filled(), air)), 6 * side);
    // Solid all around: nothing is visible.
    assert_eq!(faces(&mesh(&filled(), |_| block("stone"))), 0);
    // Solid below only (like a chunk stacked on another): the bottom goes.
    let below = |pos: IVec3| {
        if pos.y < 0 {
            block("stone")
        } else {
            BlockState::AIR
        }
    };
    assert_eq!(faces(&mesh(&filled(), below)), 5 * side);
}

/// A neighbourhood copies each neighbouring chunk's edge from that
/// chunk's own coordinates, and reads missing chunks as open sky.
#[test]
fn gather_copies_the_edges_of_the_chunks_around() {
    let mut middle = Chunk::default();
    middle.set(0, 0, 0, block("soil"));
    let mut west = Chunk::default();
    west.set(15, 0, 0, block("stone"));
    let mut corner = Chunk::default();
    corner.set(0, 15, 15, sand());
    let mut light = ChunkLight::default();
    light.set_at(IVec3::new(15, 0, 0), Light::new(3, [4, 5, 6]));
    let dark = ChunkLight::default();
    let n = Neighborhood::gather(|offset| match offset.to_array() {
        [0, 0, 0] => Some((&middle, &dark)),
        [-1, 0, 0] => Some((&west, &light)),
        [1, -1, -1] => Some((&corner, &dark)),
        _ => None,
    });
    assert_eq!(n.block(IVec3::ZERO), block("soil"));
    assert_eq!(n.light(IVec3::ZERO), Light::DARK.into());
    assert_eq!(n.block(IVec3::new(-1, 0, 0)), block("stone"));
    assert_eq!(
        n.light(IVec3::new(-1, 0, 0)),
        Light::new(3, [4, 5, 6]).into()
    );
    assert_eq!(n.block(IVec3::new(16, -1, -1)), sand());
    assert_eq!(n.block(IVec3::new(16, 16, 16)), BlockState::AIR);
    assert_eq!(n.light(IVec3::new(16, 16, 16)), OPEN_SKY.into());
}

/// Check every sample against a direct world lookup, including both
/// padded layers, partial fluid, colored light and a missing corner.
#[test]
fn gathered_rows_match_individual_voxel_lookups() {
    use crate::lighting::placed::Tints;

    let mut chunks = HashMap::new();
    let water = block("water");
    let stone = block("stone");
    for coord in ChunkCoord(IVec3::ZERO).around(1) {
        if coord.0 == IVec3::ONE {
            continue;
        }
        let mut chunk = Chunk::default();
        let mut light = ChunkLight::default();
        for (x, y, z) in Chunk::positions() {
            let local = IVec3::new(x as i32, y as i32, z as i32);
            let world = coord.origin() + local;
            let seed = (world.x + 37 * world.y + 1369 * world.z).unsigned_abs();
            light.set_at(local, Light(seed as u16));
            if coord.0 == IVec3::NEG_Y {
                chunk.fill_fluid_at(local, water);
            } else if seed.is_multiple_of(7) {
                chunk.set(x, y, z, stone);
            } else if coord.0.x >= 0 && seed.is_multiple_of(3) {
                let amount = 1 + seed as u16 % FULL_FLUID;
                chunk.set_fluid_at(local, VoxelFluid::of(water, amount), FULL_FLUID);
            }
        }
        if coord.0 == IVec3::NEG_Y {
            chunk.compact();
            assert!(
                matches!(chunk.fluid_layer(), ChunkArray::Uniform((kind, _)) if *kind == water)
            );
        }
        chunks.insert(coord, (chunk, light));
    }
    let center = ChunkCoord(IVec3::ZERO);
    chunks
        .get_mut(&center)
        .unwrap()
        .0
        .put(IVec3::ZERO, block("red_lamp"));
    let mut tints = Tints::default();
    tints.refresh(
        fixture(),
        true,
        [center].into_iter().collect(),
        |coord| chunks.contains_key(&coord),
        |coord| chunks.get(&coord).map(|(chunk, _)| chunk),
        &mut default(),
    );
    assert!(tints.get(center).is_some());
    let gathered = Neighborhood::gather_tinted(
        |offset| {
            chunks
                .get(&ChunkCoord(offset))
                .map(|(chunk, light)| (chunk, light))
        },
        |offset| tints.get(ChunkCoord(offset)),
    );
    let expected = Neighborhood::with_steps(|pos| {
        let (coord, local) = ChunkCoord::split(pos);
        let Some((chunk, light)) = chunks.get(&coord) else {
            return (BlockState::AIR, Sample::from(OPEN_SKY), (None, 0));
        };
        (
            chunk.at(local),
            Sample::at(light.at(local), tints.get(coord), local),
            (chunk.fluid_at(local), chunk.fluid_step_at(local)),
        )
    });
    assert_eq!(gathered.blocks, expected.blocks);
    assert_eq!(gathered.light, expected.light);
    assert_eq!(gathered.fluids, expected.fluids);
}

/// The neighbourhood a chunk is meshed from copies its voxels' halves,
/// so they're drawn; a neighbouring chunk's voxel of two halves is a full
/// block to the faces against it.
#[test]
fn gather_copies_the_chunks_halves() {
    let mut middle = Chunk::default();
    put_halves(&mut middle, IVec3::splat(5), double_slab());
    middle.set(0, 5, 5, block("stone"));
    let mut west = Chunk::default();
    put_halves(&mut west, IVec3::new(15, 5, 5), double_slab());
    let dark = ChunkLight::default();
    let n = Neighborhood::gather(|offset| match offset.to_array() {
        [0, 0, 0] => Some((&middle, &dark)),
        [-1, 0, 0] => Some((&west, &dark)),
        _ => None,
    });
    // The two halves' ten faces, and the stone's five, its west face
    // against the other chunk's two halves hidden.
    assert_eq!(faces(&n.mesh(fixture())), 4 * 2 + 2 + 5);
}

#[test]
fn empty_chunk_has_empty_mesh() {
    let mesh = mesh(&Chunk::default(), air);
    assert_eq!(mesh.count_vertices(), 0);
    assert_eq!(mesh.indices().unwrap().len(), 0);
}

fn vec3s(mesh: &Mesh, attribute: MeshVertexAttribute) -> Vec<Vec3> {
    let Some(VertexAttributeValues::Float32x3(values)) = mesh.attribute(attribute) else {
        panic!("missing {attribute:?}");
    };
    values.iter().map(|&v| Vec3::from(v)).collect()
}

fn vec2s(mesh: &Mesh, attribute: MeshVertexAttribute) -> Vec<Vec2> {
    let Some(VertexAttributeValues::Float32x2(values)) = mesh.attribute(attribute) else {
        panic!("missing {attribute:?}");
    };
    values.iter().map(|&v| Vec2::from(v)).collect()
}

#[test]
fn single_voxel_spans_its_unit_cube() {
    let mut chunk = Chunk::default();
    chunk.set(2, 3, 4, block("stone"));
    let positions = vec3s(&mesh(&chunk, air), Mesh::ATTRIBUTE_POSITION);
    let (min, max) = positions
        .iter()
        .fold((Vec3::MAX, Vec3::MIN), |(min, max), &p| {
            (min.min(p), max.max(p))
        });
    assert_eq!(min, Vec3::new(2.0, 3.0, 4.0));
    assert_eq!(max, Vec3::new(3.0, 4.0, 5.0));
}

/// The cube model's faces: one per side, each culled against its own
/// side, with corners starting at the bottom left of the texture and
/// running counter-clockwise from outside, so the texture is neither
/// mirrored nor rotated and side faces have their top edge at +Y.
#[test]
fn cube_faces_start_bottom_left_and_go_round() {
    let stone = fixture().state(block("stone"));
    let mut sides: Vec<Direction> = stone.faces.iter().filter_map(|f| f.cull).collect();
    sides.sort_by_key(|d| *d as u8);
    assert_eq!(sides, Direction::ALL);
    for face in &stone.faces {
        let side = face.cull.unwrap();
        assert_eq!(face.normal, side.normal().as_vec3());
        assert!(stone.occludes(side));
        let [bl, br, tr, tl] = [0, 1, 2, 3].map(|i| face.vertices[i].pos);
        let (right, up) = (br - bl, tl - bl);
        assert_eq!(right.cross(up), face.normal);
        assert_eq!(tr, bl + right + up);
        if face.normal.y == 0.0 {
            assert_eq!(up, Vec3::Y, "side face {side:?} isn't upright");
        }
        let uvs = face.vertices.iter().map(|v| v.uv).collect::<Vec<_>>();
        // `v` points down the image, so its top row is the face's top.
        assert_eq!(uvs, [Vec2::Y, Vec2::ONE, Vec2::X, Vec2::ZERO]);
    }
}

/// Each face's winding must point the same way as its normal, otherwise
/// backface culling hides the outside of the cube.
#[test]
fn faces_wind_counter_clockwise_around_their_normal() {
    for name in ["stone", "log"] {
        for state in [block(name), BlockState(block(name).0 + 1)] {
            for face in &fixture().state(state).faces {
                let [a, b, c, d] = [0, 1, 2, 3].map(|i| face.vertices[i].pos);
                for (p, q, r) in [(a, b, c), (a, c, d)] {
                    let winding = (q - p).cross(r - p).normalize();
                    assert_eq!(winding, face.normal);
                }
            }
        }
    }
}

/// The tile on each side, by the side's normal.
fn tiles(state: BlockState) -> Vec<(IVec3, String)> {
    let content = fixture();
    let mut tiles: Vec<_> = content
        .state(state)
        .faces
        .iter()
        .map(|face| {
            let id = &content.textures[face.layer as usize].template;
            (
                face.normal.as_ivec3(),
                id.trim_start_matches("fixture:").to_owned(),
            )
        })
        .collect();
    tiles.sort_by_key(|(normal, _)| normal.to_array());
    tiles
}

fn tile_on(state: BlockState, normal: IVec3) -> String {
    tiles(state)
        .into_iter()
        .find(|(n, _)| *n == normal)
        .unwrap()
        .1
}

#[test]
fn grass_has_a_top_sides_and_a_dirt_bottom() {
    let grass = grass();
    assert_eq!(tile_on(grass, IVec3::Y), "turf");
    assert_eq!(tile_on(grass, IVec3::NEG_Y), "soil");
    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        assert_eq!(tile_on(grass, side), "soil_turf");
    }
    assert_eq!(tile_on(block("stone"), IVec3::Y), "stone");
}

/// A log has rings on the ends of its axis and bark around it.
#[test]
fn logs_show_their_rings_along_their_axis() {
    let log = fixture().block("fixture:log").unwrap();
    for (axis, normal) in [("y", IVec3::Y), ("x", IVec3::X), ("z", IVec3::Z)] {
        let state = log.state(&[("axis", axis)]).unwrap();
        for (side, tile) in tiles(state) {
            let expected = if side.abs() == normal {
                "log_top"
            } else {
                "log_side"
            };
            assert_eq!(tile, expected, "axis {axis}, side {side}");
        }
    }
}

#[test]
fn each_face_samples_its_own_tile_layer() {
    let mut chunk = Chunk::default();
    chunk.set(1, 1, 1, grass());
    let mesh = mesh(&chunk, air);
    let normals = vec3s(&mesh, Mesh::ATTRIBUTE_NORMAL);
    let content = fixture();
    for (normal, face) in normals.iter().zip(faces_of(&mesh)) {
        let tile = tile_on(grass(), normal.as_ivec3());
        let template = &content.textures[face[0] as usize].template;
        assert_eq!(*template, format!("fixture:{tile}"));
    }
}

/// Mod `test` plus a `wall` that covers every side but draws nothing, a
/// `lid` ([`defaria_core::content::QUAD`]: a top face, covering only its top),
/// a `pair` (a top and a bottom face with no `cull`) and a one-triangle
/// `tri`.
fn shapes() -> Content {
    let content = test_mod(&[
        (
            "models/wall.json5",
            r#"{ slots: { all: null }, occludes: ["up", "down", "north", "south", "east", "west"], faces: [] }"#,
        ),
        (
            "models/tri.json5",
            r#"{ slots: { all: null }, faces: [{ texture: "all", cull: "up", vertices: [
                { pos: [0, 1, 1], uv: [0, 1] }, { pos: [1, 1, 1], uv: [1, 1] }, { pos: [1, 1, 0], uv: [1, 0] },
            ] }] }"#,
        ),
        (
            "blocks/wall.json5",
            r#"{ model: "wall", textures: { all: "a" } }"#,
        ),
        (
            "blocks/lid.json5",
            r#"{ model: "quad", textures: { all: "a" } }"#,
        ),
        (
            "blocks/pair.json5",
            r#"{ model: "pair", textures: { top: "a", bottom: "a" } }"#,
        ),
        (
            "blocks/tri.json5",
            r#"{ model: "tri", textures: { all: "a" } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    content
}

fn shape(content: &Content, name: &str) -> BlockState {
    content.default_state(&format!("test:{name}")).unwrap()
}

/// A face is hidden by what its neighbour covers on the side facing it,
/// not by what the neighbour covers on the far side.
#[test]
fn faces_are_hidden_by_the_side_of_the_neighbour_facing_them() {
    let content = shapes();
    let (lid, wall) = (shape(&content, "lid"), shape(&content, "wall"));
    // A lid under a lid: the upper one covers only its top, not the
    // bottom facing the lower lid's face, so both faces show.
    let mut chunk = Chunk::default();
    chunk.set(1, 1, 1, lid);
    chunk.set(1, 2, 1, lid);
    assert_eq!(chunk_mesh(&chunk, &content, air).count_vertices(), 8);
    // A wall covers its bottom, so the lid's face under it goes.
    chunk.set(1, 2, 1, wall);
    assert_eq!(chunk_mesh(&chunk, &content, air).count_vertices(), 0);
    // A lid on the far side of the chunk border, under a wall outside it.
    let mut edge = Chunk::default();
    edge.set(1, CHUNK_SIZE - 1, 1, lid);
    assert_eq!(chunk_mesh(&edge, &content, |_| wall).count_vertices(), 0);
    assert_eq!(chunk_mesh(&edge, &content, air).count_vertices(), 4);
}

/// Faces with no `cull` side draw even when buried.
#[test]
fn faces_without_a_cull_side_always_draw() {
    let content = shapes();
    let mut chunk = Chunk::default();
    chunk.set(1, 1, 1, shape(&content, "pair"));
    let wall = |_| shape(&content, "wall");
    let mesh = chunk_mesh(&chunk, &content, wall);
    assert_eq!(mesh.count_vertices(), 8);
    for (x, y, z) in [
        (0, 1, 1),
        (2, 1, 1),
        (1, 0, 1),
        (1, 2, 1),
        (1, 1, 0),
        (1, 1, 2),
    ] {
        chunk.set(x, y, z, shape(&content, "wall"));
    }
    assert_eq!(chunk_mesh(&chunk, &content, air).count_vertices(), 8);
}

/// A three-vertex face is one triangle: three vertices, three indices.
#[test]
fn triangles_mesh_as_one_triangle() {
    let content = shapes();
    let mut chunk = Chunk::default();
    chunk.set(2, 2, 2, shape(&content, "tri"));
    chunk.set(4, 2, 2, shape(&content, "lid"));
    let mesh = chunk_mesh(&chunk, &content, air);
    assert_eq!(mesh.count_vertices(), 3 + 4);
    let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
    assert_eq!(indices, [0, 1, 2, 3, 4, 5, 3, 5, 6]);
}

/// One face's shading, read back from the mesh: each corner's ambient
/// occlusion and light (sky, red, green, blue, 255 at level 15), in
/// corner order.
#[derive(Debug, PartialEq)]
struct Shading {
    occlusion: [u8; 4],
    light: [[u8; 4]; 4],
}

fn faces_of(mesh: &Mesh) -> Vec<[u32; 2]> {
    let Some(VertexAttributeValues::Uint32x2(faces)) = mesh.attribute(ATTRIBUTE_FACE) else {
        panic!("no face attribute");
    };
    faces.clone()
}

/// The shading of the face of block `pos` facing `normal`.
fn shading(mesh: &Mesh, pos: IVec3, normal: IVec3) -> Shading {
    let positions = vec3s(mesh, Mesh::ATTRIBUTE_POSITION);
    let normals = vec3s(mesh, Mesh::ATTRIBUTE_NORMAL);
    let Some(VertexAttributeValues::Uint32x4(lights)) = mesh.attribute(ATTRIBUTE_LIGHT) else {
        panic!("no light attribute");
    };
    let faces = faces_of(mesh);
    let center = pos.as_vec3() + Vec3::splat(0.5) + normal.as_vec3() * 0.5;
    let first = (0..positions.len())
        .step_by(4)
        .find(|&i| {
            let middle = (positions[i] + positions[i + 2]) / 2.0;
            normals[i] == normal.as_vec3() && middle.distance(center) < 1e-4
        })
        .unwrap_or_else(|| panic!("no face of {pos} facing {normal}"));
    // Every vertex of a face carries the same corners.
    for i in first..first + 4 {
        assert_eq!((lights[i], faces[i]), (lights[first], faces[first]));
    }
    Shading {
        occlusion: faces[first][1].to_le_bytes(),
        light: lights[first].map(u32::to_le_bytes),
    }
}

/// `blocks` in the voxels at their positions, and air elsewhere. A fluid
/// fills its voxel's fluid, with air for its block.
fn neighborhood(blocks: &[(IVec3, BlockState)], light: impl Fn(IVec3) -> Light) -> Neighborhood {
    Neighborhood::with_fluid(|pos| {
        let block = blocks
            .iter()
            .find(|(p, _)| *p == pos)
            .map_or(BlockState::AIR, |(_, b)| *b);
        let (block, fluid) = split_fluid(fixture(), block);
        (block, light(pos), fluid)
    })
}

const FULL: [u8; 4] = [255, 0, 0, 0];

#[test]
fn open_faces_have_no_occlusion() {
    let pos = IVec3::new(5, 5, 5);
    let mesh = neighborhood(&[(pos, block("stone"))], |_| OPEN_SKY).mesh(fixture());
    for normal in Direction::ALL.map(Direction::normal) {
        let shading = shading(&mesh, pos, normal);
        assert_eq!(shading.occlusion, [OPEN; 4], "{normal}");
        assert_eq!(shading.light, [FULL; 4]);
    }
}

/// A block beside the face's front voxel darkens the two corners on that
/// side; one only diagonally across darkens just its corner; two on both
/// sides of a corner close it completely.
#[test]
fn neighbours_occlude_the_corners_they_touch() {
    let stone = block("stone");
    let pos = IVec3::new(5, 5, 5);
    let up = IVec3::Y;
    // The top face's corners run (0,1,1), (1,1,1), (1,1,0), (0,1,0).
    let top = |others: &[IVec3]| {
        let mut blocks = vec![(pos, stone)];
        blocks.extend(others.iter().map(|&o| (pos + up + o, stone)));
        shading(
            &neighborhood(&blocks, |_| OPEN_SKY).mesh(fixture()),
            pos,
            up,
        )
        .occlusion
    };
    assert_eq!(top(&[IVec3::X]), [3, 2, 2, 3], "east edge");
    assert_eq!(
        top(&[IVec3::new(1, 0, 1)]),
        [3, 2, 3, 3],
        "south-east diagonal"
    );
    assert_eq!(top(&[IVec3::X, IVec3::Z]), [2, 0, 2, 3], "east and south");
    assert_eq!(
        top(&[IVec3::X, IVec3::Z, IVec3::new(1, 0, 1)]),
        [2, 0, 2, 3],
        "the diagonal doesn't matter once both edges are blocked"
    );
}

/// A corner's light is the average of the voxels around it that aren't
/// opaque.
#[test]
fn corner_light_averages_the_open_voxels_around_it() {
    let stone = block("stone");
    let pos = IVec3::new(5, 5, 5);
    // Sky 15 on the east half of the layer above, 7 on the west half;
    // a block north-west above blocks a voxel, whose light is ignored.
    let light = |p: IVec3| {
        let sky = if p.x > pos.x { 15 } else { 7 };
        Light::new(sky, [0, 0, 0])
    };
    let blocks = [(pos, stone), (pos + IVec3::new(-1, 1, -1), stone)];
    let shading = shading(&neighborhood(&blocks, light).mesh(fixture()), pos, IVec3::Y);
    let level = |avg: f32| (avg * LEVEL_STEP).round() as u8;
    // Corners (0,1,1) and (0,1,0) see only west voxels; (1,1,*) see two
    // of each. (0,1,0) has its diagonal blocked, leaving three.
    assert_eq!(
        shading.light.map(|c| c[0]),
        [level(7.0), level(11.0), level(11.0), level(7.0)]
    );
    assert_eq!(shading.occlusion, [3, 3, 3, 2]);
}

/// With both edges of a corner blocked, light can't get round to it, so
/// the diagonal voxel's light is left out even when it's open.
#[test]
fn closed_corners_ignore_the_diagonal() {
    let stone = block("stone");
    let pos = IVec3::new(5, 5, 5);
    // Bright only at the open diagonal above the (1, 1, 1) corner.
    let diagonal = pos + IVec3::new(1, 1, 1);
    let light = |p: IVec3| Light::new(if p == diagonal { 15 } else { 3 }, [0; 3]);
    let blocks = [
        (pos, stone),
        (pos + IVec3::new(1, 1, 0), stone),
        (pos + IVec3::new(0, 1, 1), stone),
    ];
    let shading = shading(&neighborhood(&blocks, light).mesh(fixture()), pos, IVec3::Y);
    let level = |avg: f32| (avg * LEVEL_STEP).round() as u8;
    assert_eq!(shading.occlusion[1], 0, "corner (1, 1, 1) is closed");
    assert_eq!(
        shading.light[1][0],
        level(3.0),
        "only the front voxel counts"
    );
}

/// Block light averages per colour channel, like the sky's.
#[test]
fn coloured_light_averages_per_channel() {
    let pos = IVec3::new(5, 5, 5);
    let light = |_| Light::new(0, [15, 3, 0]);
    let shading = shading(
        &neighborhood(&[(pos, block("stone"))], light).mesh(fixture()),
        pos,
        IVec3::X,
    );
    assert_eq!(shading.light, [[0, 255, 51, 0]; 4]);
}

/// The faces of a block that gives off light are drawn fully lit.
#[test]
fn light_sources_glow() {
    let pos = IVec3::new(5, 5, 5);
    let blocks = [
        (pos, block("red_lamp")),
        (pos + IVec3::new(1, 1, 0), block("stone")),
    ];
    let shading = shading(
        &neighborhood(&blocks, |_| Light::DARK).mesh(fixture()),
        pos,
        IVec3::Y,
    );
    assert_eq!(shading.occlusion, [OPEN; 4]);
    assert_eq!(shading.light, [[0, 255, 255, 255]; 4]);
}

/// A face that glows is drawn at its level at least, brighter where the
/// light around it is, and keeps its shadows; the block's other faces are
/// lit as any block's are.
#[test]
fn faces_glow_at_their_own_level() {
    let content = test_content(&[(
        "blocks/oven.json5",
        r#"{
            model: "fixture:cube",
            textures: { all: "fixture:machine_side" },
            light: [4, 2, 1],
            glows: { up: 9 },
        }"#,
    )]);
    let pos = IVec3::new(5, 5, 5);
    let blocks = [
        (pos, content.default_state("test:oven").unwrap()),
        (pos + IVec3::new(1, 1, 0), block("stone")),
    ];
    let mesh = neighborhood(&blocks, |_| Light::new(0, [12, 0, 0])).mesh(&content);
    let up = shading(&mesh, pos, IVec3::Y);
    assert_eq!(up.light, [[0, 12 * 17, 9 * 17, 9 * 17]; 4]);
    assert_ne!(up.occlusion, [OPEN; 4]);
    let west = shading(&mesh, pos, IVec3::NEG_X);
    assert_eq!(west.light, [[0, 12 * 17, 0, 0]; 4]);
}

/// In a voxel of two halves, each half's faces glow as its own block's do.
#[test]
fn a_half_glows_beside_one_that_doesnt() {
    let content = test_content(&[(
        "blocks/ember.json5",
        r#"{
            model: "fixture:slab_top",
            textures: { all: "fixture:machine_side" },
            glows: { up: 9 },
        }"#,
    )]);
    let pos = IVec3::splat(5);
    // Its number isn't the fixture's: shapes' blocks come after every mod's.
    let bottom = content
        .block_state("fixture:slab(fixture:stone)", &[("half", "bottom")])
        .unwrap();
    let ember = content.default_state("test:ember").unwrap();
    let halves = content.combine(bottom, ember).unwrap();
    let VoxelBlock::Halves(pair) = halves else {
        panic!("not two halves");
    };
    let state = content.voxel_state(halves).unwrap();
    let mesh = neighborhood(&[(pos, state)], |_| Light::new(0, [2, 0, 0]))
        .with_halves(pos, pair)
        .mesh(&content);
    let up = shading(&mesh, pos, IVec3::Y);
    assert_eq!(up.light, [[0, 9 * 17, 9 * 17, 9 * 17]; 4]);
    let down = shading(&mesh, pos, IVec3::NEG_Y);
    assert_eq!(down.light, [[0, 2 * 17, 0, 0]; 4]);
}

/// A triangle's three vertices are its first three corners, each with its
/// own light, and it blends flat across them: no twist (which unpacking
/// checks).
#[test]
fn triangles_blend_flat_between_their_corners() {
    let mesh = shapes();
    let mut chunk = Chunk::default();
    chunk.set(2, 2, 2, shape(&mesh, "tri"));
    let corners: Vec<Vec2> = vec2s(&chunk_mesh(&chunk, &mesh, air), ATTRIBUTE_CORNER);
    assert_eq!(corners, [Vec2::ZERO, Vec2::X, Vec2::ONE]);

    // In a mesh, with light differing at each corner.
    let pos = IVec3::new(2, 2, 2);
    let light = |p: IVec3| Light::new((p.x * 3 + p.z) as u8, [0; 3]);
    let tri = shape(&mesh, "tri");
    let built = Neighborhood::from_fn(|p| (if p == pos { tri } else { BlockState::AIR }, light(p)))
        .mesh(&mesh);
    let Some(VertexAttributeValues::Uint32x4(lights)) = built.attribute(ATTRIBUTE_LIGHT) else {
        panic!("no light attribute");
    };
    let sky = lights[0].map(|corner| corner.to_le_bytes()[0] as i32);
    assert_ne!(sky[0], sky[1]);
    assert_ne!(sky[0], sky[2]);
    assert_eq!(sky[3], 0, "there's no fourth corner");
}

/// Faces per mesh, opaque, cut-out and translucent, of `blocks` (by
/// name, at chunk-local positions) in open air.
fn split(blocks: &[(IVec3, &str)]) -> [usize; 3] {
    let blocks: Vec<_> = blocks.iter().map(|&(p, b)| (p, block(b))).collect();
    let meshes = neighborhood(&blocks, |_| OPEN_SKY).meshes(fixture());
    [Render::Opaque, Render::Cutout, Render::Translucent].map(|r| faces(meshes.get(r)))
}

const A: IVec3 = IVec3::new(5, 5, 5);
const B: IVec3 = IVec3::new(6, 5, 5);

/// Each block's faces go in the mesh for how it's drawn. Water is
/// double-sided: each face twice, front and back; glass isn't.
#[test]
fn faces_go_in_the_mesh_for_their_render() {
    assert_eq!(split(&[(A, "stone")]), [6, 0, 0]);
    assert_eq!(split(&[(A, "leaves")]), [0, 6, 0]);
    assert_eq!(split(&[(A, "glass")]), [0, 0, 6]);
    assert_eq!(split(&[(A, "water")]), [0, 0, 12]);
    // Lava glows, but it's opaque; double-sided like water.
    assert_eq!(split(&[(A, "lava")]), [12, 0, 0]);
}

/// You can be inside a fluid, so even opaque lava doesn't hide a solid
/// opaque block's face: the floor and walls around a lava pool are
/// still drawn, and seen from inside it the world doesn't show through
/// them. Against anything else, only one face is drawn where they
/// meet, so the two don't fight over the same plane: lava's (double
/// sided, 12 faces alone).
#[test]
fn fluids_keep_solid_faces_and_draw_one_face_elsewhere() {
    // Stone's face against the lava stays; the lava's against the
    // stone goes.
    assert_eq!(split(&[(A, "stone"), (B, "lava")]), [6 + 10, 0, 0]);
    assert_eq!(split(&[(A, "lava"), (B, "lava")]), [20, 0, 0]);
    assert_eq!(split(&[(A, "stone"), (B, "water")]), [6, 0, 10]);
    // Water, glass and leaves lose their face against lava.
    assert_eq!(split(&[(A, "water"), (B, "lava")]), [12, 0, 10]);
    assert_eq!(split(&[(A, "glass"), (B, "lava")]), [12, 0, 5]);
    assert_eq!(split(&[(A, "leaves"), (B, "lava")]), [12, 5, 0]);
}

/// The translucent mesh of these fluids, each with its amount (`None`
/// for full), in air.
fn fluid_mesh(blocks: &[(IVec3, &str, Option<u16>)]) -> Mesh {
    fluid_mesh_on(BlockState::AIR, blocks)
}

/// The same, standing on a `floor` just under them.
fn fluid_mesh_on(floor: BlockState, blocks: &[(IVec3, &str, Option<u16>)]) -> Mesh {
    fluid_meshes_on(floor, blocks).translucent
}

fn fluid_meshes_on(floor: BlockState, blocks: &[(IVec3, &str, Option<u16>)]) -> ChunkMeshes {
    let lowest = blocks.iter().map(|(pos, ..)| pos.y).min().unwrap();
    Neighborhood::with_fluid(|pos| {
        let empty = if pos.y == lowest - 1 {
            floor
        } else {
            BlockState::AIR
        };
        blocks.iter().find(|(p, _, _)| *p == pos).map_or(
            (empty, OPEN_SKY, None),
            |&(_, b, kept)| {
                let fluid = VoxelFluid::of(block(b), kept.unwrap_or(FULL_FLUID));
                (BlockState::AIR, OPEN_SKY, fluid)
            },
        )
    })
    .meshes(fixture())
}

fn positions(mesh: &Mesh) -> Vec<Vec3> {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        panic!("no positions");
    };
    positions.iter().map(|&p| Vec3::from(p)).collect()
}

/// Fluid that isn't full is drawn at the next of 16 heights up: its top
/// lowered, and its sides cut short, their texture cut rather than
/// squashed.
#[test]
fn fluid_is_drawn_at_its_height() {
    let half = fluid_mesh(&[(A, "water", Some(FULL_FLUID / 2))]);
    assert_eq!(faces(&half), 12, "six faces, front and back");
    let top = positions(&half).iter().map(|p| p.y).fold(0.0, f32::max);
    assert_eq!(top, A.y as f32 + 0.5);
    // A sliver still shows, a sixteenth high.
    let sliver = fluid_mesh(&[(A, "water", Some(1))]);
    let top = positions(&sliver).iter().map(|p| p.y).fold(0.0, f32::max);
    assert_eq!(top, A.y as f32 + 1.0 / 16.0);
    // Fluid's texture comes from where it is (see `meshing::scroll::uv_at`):
    // `v` runs down the sides, so a half-high side shows half a tile, cut
    // rather than squashed, and the top runs along Z.
    let Some(VertexAttributeValues::Float32x2(uvs)) = half.attribute(Mesh::ATTRIBUTE_UV_0) else {
        panic!("no uvs");
    };
    let mut vs: Vec<f32> = uvs.iter().map(|uv| uv[1]).collect();
    vs.sort_by(f32::total_cmp);
    vs.dedup();
    let (y, z) = (A.y as f32, A.z as f32);
    assert_eq!(vs, [-(y + 0.5), -y, z, z + 1.0]);
}

/// Between two voxels of the same fluid, no side shows: the higher
/// one's top slopes down to meet the lower one's at the corners they
/// share, halfway between their heights.
#[test]
fn fluid_slopes_down_to_lower_fluid() {
    let mesh = fluid_mesh(&[(A, "water", None), (B, "water", Some(FULL_FLUID / 4))]);
    // Each: top, bottom and three sides.
    assert_eq!(faces(&mesh), 2 * 10);
    let mut heights: Vec<(f32, f32)> = positions(&mesh)
        .into_iter()
        .filter(|p| p.y > A.y as f32)
        .map(|p| (p.x, p.y - A.y as f32))
        .collect();
    heights.sort_by(|a, b| a.partial_cmp(b).unwrap());
    heights.dedup();
    assert_eq!(heights, [(5.0, 1.0), (6.0, 0.625), (7.0, 0.25)]);
    let level = fluid_mesh(&[(A, "water", Some(490)), (B, "water", Some(500))]);
    assert_eq!(faces(&level), 2 * 10, "drawn as high: flat");
    let top = positions(&level).iter().map(|p| p.y).fold(0.0, f32::max);
    assert_eq!(top, A.y as f32 + 0.5);
}

/// The edges of a mesh's front faces, each as a sorted pair of corners
/// in 64ths of a block, in no order.
fn front_edges(mesh: &Mesh) -> Vec<[[i32; 3]; 2]> {
    let positions = positions(mesh);
    let faces = faces_of(mesh);
    // Exact in 1/64ths of a block: heights are sixteenths, averaged.
    let key = |p: Vec3| (p * 64.0).round().as_ivec3().to_array();
    let mut edges = Vec::new();
    for (quad, flags) in positions.chunks(4).zip(faces.chunks(4)) {
        if flags[0][0] & BACK_FACE != 0 {
            continue;
        }
        for i in 0..4 {
            let mut edge = [key(quad[i]), key(quad[(i + 1) % 4])];
            edge.sort();
            edges.push(edge);
        }
    }
    edges
}

/// However uneven water is, its faces join without gaps or overlaps:
/// it's a closed surface, every edge of a face shared with exactly one
/// other face. (It stands on leaves, which don't hide its bottom.)
#[test]
fn uneven_fluid_is_closed() {
    let amounts = [None, Some(900), Some(400), Some(120), Some(1)];
    let mut blocks = Vec::new();
    for x in 0..4 {
        for z in 0..3 {
            let amount = amounts[(x + 2 * z) as usize % amounts.len()];
            blocks.push((IVec3::new(4 + x, 5, 4 + z), "water", amount));
        }
    }
    // Some more on top of one that's full, and a sliver on another.
    blocks.push((IVec3::new(4, 6, 4), "water", Some(300)));
    blocks.push((IVec3::new(7, 6, 5), "water", Some(1)));
    let mesh = fluid_mesh_on(block("leaves"), &blocks);
    let mut edges = front_edges(&mesh);
    edges.sort();
    let mut counts: Vec<([[i32; 3]; 2], usize)> = Vec::new();
    for edge in edges {
        match counts.last_mut() {
            Some((last, n)) if *last == edge => *n += 1,
            _ => counts.push((edge, 1)),
        }
    }
    let odd: Vec<_> = counts.iter().filter(|(_, n)| *n != 2).collect();
    assert!(odd.is_empty(), "edges not shared by two faces: {odd:?}");
}

/// Meshing reads the fluid amounts from the chunks themselves, across
/// a chunk border too: half a block of water against a quarter in the
/// next chunk slopes down to meet it.
#[test]
fn fluid_heights_come_from_the_chunks_across_borders() {
    let (here, there) = (IVec3::new(15, 5, 5), IVec3::new(0, 5, 5));
    let mut middle = Chunk::default();
    let water = |amount| VoxelFluid::of(block("water"), amount);
    middle.set_fluid_at(here, water(FULL_FLUID / 2), FULL_FLUID);
    let mut east = Chunk::default();
    east.set_fluid_at(there, water(FULL_FLUID / 4), FULL_FLUID);
    let light = ChunkLight::default();
    let meshes = Neighborhood::gather(|offset| match offset {
        IVec3::ZERO => Some((&middle, &light)),
        IVec3::X => Some((&east, &light)),
        _ => None,
    })
    .meshes(fixture());
    let positions = positions(&meshes.translucent);
    let top = positions.iter().map(|p| p.y).fold(0.0, f32::max);
    assert_eq!(top, 5.5);
    // The corners on the border are halfway between the two.
    let border: Vec<f32> = positions
        .iter()
        .filter(|p| p.x == 16.0 && p.y > 5.0)
        .map(|p| p.y)
        .collect();
    assert!(!border.is_empty());
    assert!(border.iter().all(|&y| y == 5.375), "{border:?}");
}

/// The meshes of a row of three voxels of water along X, from `A`, with
/// `block_id` in the middle one holding `amount` of it, on a `floor`.
fn waterlogged(block_id: &str, amount: u16, floor: BlockState) -> ChunkMeshes {
    let middle = A + IVec3::X;
    Neighborhood::with_fluid(|pos| {
        let water = VoxelFluid::full(block("water"));
        match pos - A {
            IVec3 {
                x: 0..=2,
                y: 0,
                z: 0,
            } if pos == middle => (
                block(block_id),
                OPEN_SKY,
                VoxelFluid::of(water.kind, amount),
            ),
            IVec3 {
                x: 0..=2,
                y: 0,
                z: 0,
            } => (BlockState::AIR, OPEN_SKY, Some(water)),
            IVec3 { y: -1, .. } => (floor, OPEN_SKY, None),
            _ => (BlockState::AIR, OPEN_SKY, None),
        }
    })
    .meshes(fixture())
}

/// The heights of the top corners of a mesh's faces, above `A`'s bottom,
/// lowest first, without repeats.
fn top_heights(mesh: &Mesh) -> Vec<f32> {
    let mut heights: Vec<f32> = positions(mesh)
        .iter()
        .map(|p| p.y - A.y as f32)
        .filter(|&y| y > 0.0)
        .collect();
    heights.sort_by(f32::total_cmp);
    heights.dedup();
    heights
}

/// A slab in a pond, its half of the voxel full of water, is drawn under
/// an unbroken surface: the water's top runs across it flat, a full block
/// high, with no sides between, and the slab's own faces show. The water
/// has no face where the slab covers its voxel's bottom.
#[test]
fn a_slab_in_water_is_under_an_unbroken_surface() {
    let row = waterlogged("slab(stone)", FULL_FLUID / 2, block("leaves"));
    assert_eq!(top_heights(&row.translucent), [1.0]);
    // Three tops, two bottoms, two ends and six sides, front and back.
    assert_eq!(faces(&row.translucent), 2 * 13);
    assert!(faces(&row.opaque) >= 5, "the slab shows");
}

/// Water in a slab's voxel slopes like any other: with a quarter block in
/// its half, its own height is three quarters up the voxel, and the
/// corners it shares with the full water beside it are halfway between,
/// counting the slab's water as the same fluid.
#[test]
fn water_in_a_slab_slopes_with_the_water_beside_it() {
    let row = waterlogged("slab(stone)", FULL_FLUID / 4, block("leaves"));
    assert_eq!(top_heights(&row.translucent), [0.875, 1.0]);
}

/// A tuft in water is drawn in the cut-out mesh with the water around it
/// whole, its surface unbroken.
#[test]
fn a_tuft_in_water_keeps_the_surface_whole() {
    let row = waterlogged("tuft", FULL_FLUID, block("stone"));
    assert!(faces(&row.cutout) > 0, "the tuft shows");
    // Three tops, two ends and six sides.
    assert_eq!(faces(&row.translucent), 2 * 11);
    assert_eq!(top_heights(&row.translucent), [1.0]);
}

/// Lava in a slab's voxel hides the face of water beside it, as lava
/// alone does, so only one face is drawn there.
#[test]
fn fluid_in_a_block_hides_faces_as_alone() {
    let lava = VoxelFluid::of(block("lava"), FULL_FLUID / 2);
    let meshes = Neighborhood::with_fluid(|pos| match pos {
        A => (
            BlockState::AIR,
            OPEN_SKY,
            Some(VoxelFluid::full(block("water"))),
        ),
        B => (block("slab(stone)"), OPEN_SKY, lava),
        _ => (BlockState::AIR, OPEN_SKY, None),
    })
    .meshes(fixture());
    assert_eq!(
        faces(&meshes.translucent),
        2 * 5,
        "water's face against the lava goes"
    );
}

/// A fluid beside a lower one that's opaque is drawn from that one's
/// surface up: you see its side over it, not through it.
#[test]
fn a_fluids_side_shows_over_a_lower_one() {
    let side = |water: u16, lava: u16| -> Vec<f32> {
        let blocks = [(A, "water", Some(water)), (B, "lava", Some(lava))];
        let mesh = fluid_mesh_on(block("stone"), &blocks);
        let mut heights: Vec<f32> = (positions(&mesh).chunks(4))
            .filter(|quad| quad.iter().all(|p| p.x == B.x as f32))
            .flat_map(|quad| quad.iter().map(|p| p.y - A.y as f32))
            .collect();
        heights.sort_by(f32::total_cmp);
        heights.dedup();
        heights
    };
    // Held lights reach it in the water, not in the lava.
    let blocks = [(A, "water", None), (B, "lava", Some(250))];
    let mesh = fluid_mesh_on(block("stone"), &blocks);
    let strip = (lit_from_front(&mesh).into_iter())
        .find(|(quad, _)| quad.iter().all(|p| p.x == B.x as f32));
    assert!(!strip.expect("a strip").1);
    // And the light of the air over the lava, where it's dark in it.
    // Under a roof, that of the water.
    for roof in [false, true] {
        let lit = Neighborhood::with_fluid(|pos| {
            let fluid = match pos {
                A => VoxelFluid::of(block("water"), FULL_FLUID),
                B => VoxelFluid::of(block("lava"), 250),
                _ => None,
            };
            let solid = pos.y < A.y || roof && pos.y > A.y;
            let sky = if (pos.y > A.y) != roof { 15 } else { 0 };
            let around = if solid {
                block("stone")
            } else {
                BlockState::AIR
            };
            (around, Light::new(sky, [0; 3]), fluid)
        })
        .meshes(fixture());
        let strip = face_light(&lit.translucent, Vec3::X);
        assert!(strip.iter().all(|&sky| sky > 0), "{roof}: {strip:?}");
    }
    assert_eq!(side(FULL_FLUID, 250), [0.25, 1.0]);
    assert_eq!(side(750, 500), [0.5, 0.75]);
    assert_eq!(side(500, 500), [0.0; 0]);
    assert_eq!(side(250, FULL_FLUID), [0.0; 0]);
    assert_eq!(side(FULL_FLUID, FULL_FLUID), [0.0; 0]);
}

/// Lava's side shows over shallower oil too, though both are opaque.
#[test]
fn lavas_side_shows_over_lower_oil() {
    let blocks = [(A, "lava", None), (B, "oil", Some(250))];
    let mesh = fluid_meshes_on(block("stone"), &blocks).opaque;
    // Each face between the two, by its lowest corner and its highest.
    let between: Vec<[f32; 2]> = (positions(&mesh).chunks(4))
        .filter(|quad| quad.iter().all(|p| p.x == B.x as f32))
        .map(|quad| {
            let heights = quad.iter().map(|p| p.y - A.y as f32);
            [
                heights.clone().fold(f32::INFINITY, f32::min),
                heights.fold(f32::NEG_INFINITY, f32::max),
            ]
        })
        .collect();
    assert!(between.contains(&[0.25, 1.0]), "{between:?}");
}

/// Where the lower fluid's surface slopes, the side over it starts from it
/// at each end, on either side of it.
#[test]
fn a_fluids_side_starts_from_the_lower_ones_slope() {
    for (water, lava) in [(A, B), (B, A)] {
        let out = lava - water;
        // The lava is lower behind, and lower still at one end.
        let blocks = [
            (water, "water", None),
            (lava, "lava", Some(750)),
            (lava + out, "lava", Some(250)),
            (lava + IVec3::Z, "lava", Some(250)),
        ];
        let mesh = fluid_mesh_on(block("stone"), &blocks);
        let foot = |z: i32| {
            (positions(&mesh).chunks(4))
                .filter(|quad| quad.iter().all(|p| p.x == B.x as f32))
                .flatten()
                .filter(|p| p.z == z as f32)
                .map(|p| p.y - A.y as f32)
                .fold(f32::INFINITY, f32::min)
        };
        let feet = [foot(A.z), foot(A.z + 1)];
        assert_eq!(feet, [0.75, 0.5], "water at {water}");
    }
}

/// A sliver of water on a pond's surface is drawn on top of it, and the
/// pond's top stays hidden under it, so the surface has no hole.
#[test]
fn a_sliver_on_a_surface_leaves_no_hole() {
    let mesh = fluid_mesh(&[(A, "water", None), (A + IVec3::Y, "water", Some(1))]);
    // Below: bottom and four sides; above: top and four sides.
    assert_eq!(faces(&mesh), 2 * 10);
    let top = positions(&mesh).iter().map(|p| p.y).fold(0.0, f32::max);
    assert_eq!(top, A.y as f32 + 1.0 + 1.0 / 16.0);
}

/// A sliver lying on a full voxel of its own fluid, drawn at no height
/// (as the server draws one, see `Chunk::redraw_fluid_at`), is the surface
/// of what it lies on: its top is a block up, not a sixteenth above it.
#[test]
fn a_sliver_drawn_at_no_height_is_the_surface() {
    let water = block("water");
    let meshes = Neighborhood::with_steps(|pos| {
        let fluid = if pos == A {
            (Some(VoxelFluid::full(water)), FLUID_STEPS)
        } else if pos == A + IVec3::Y {
            (VoxelFluid::of(water, 4), 0)
        } else {
            (None, 0)
        };
        (BlockState::AIR, OPEN_SKY, fluid)
    })
    .meshes(fixture());
    let top = positions(&meshes.translucent)
        .iter()
        .map(|p| p.y)
        .fold(f32::MIN, f32::max);
    assert_eq!(top, A.y as f32 + 1.0);
}

/// Fluid with the same fluid above it is drawn full height, so a falling
/// column has no seams, and has no top.
#[test]
fn fluid_under_fluid_is_full_height() {
    let column = fluid_mesh(&[(A, "water", Some(100)), (A + IVec3::Y, "water", Some(100))]);
    assert_eq!(faces(&column), 2 * 10);
    let lower_sides_top = positions(&column)
        .into_iter()
        .filter(|p| p.y <= A.y as f32 + 1.0)
        .map(|p| p.y)
        .fold(0.0, f32::max);
    assert_eq!(lower_sides_top, A.y as f32 + 1.0);
}

/// A full block over fluid hides its top only if the fluid is full: a
/// lowered top lies inside the voxel, below the block.
#[test]
fn a_block_over_fluid_hides_only_a_full_top() {
    let stone = (A + IVec3::Y, "stone", None);
    assert_eq!(faces(&fluid_mesh(&[(A, "water", None), stone])), 2 * 5);
    assert_eq!(faces(&fluid_mesh(&[(A, "water", Some(500)), stone])), 2 * 6);
}

/// Nothing is hidden next to a cut-out block, not even another one:
/// its holes show what's behind. An opaque block still hides a
/// cut-out's face against it.
#[test]
fn faces_next_to_cut_outs_are_not_culled() {
    assert_eq!(split(&[(A, "leaves"), (B, "leaves")]), [0, 12, 0]);
    assert_eq!(split(&[(A, "stone"), (B, "leaves")]), [6, 5, 0]);
}

/// Faces between two of the same translucent block are hidden, so
/// glass walls and water look like one body; against anything else
/// both faces show.
#[test]
fn faces_between_the_same_translucent_block_are_culled() {
    // Water is double-sided, so two faces each.
    assert_eq!(split(&[(A, "glass"), (B, "glass")]), [0, 0, 10]);
    assert_eq!(split(&[(A, "water"), (B, "water")]), [0, 0, 20]);
    assert_eq!(split(&[(A, "glass"), (B, "water")]), [0, 0, 6 + 12]);
    assert_eq!(split(&[(A, "stone"), (B, "glass")]), [6, 0, 5]);
    assert_eq!(split(&[(A, "leaves"), (B, "glass")]), [0, 6, 6]);
}

/// Stained glass of one color is one pane, but between two colors
/// both faces show, and between stained and plain glass too.
#[test]
fn a_seam_shows_between_two_colors_of_stained_glass() {
    let split = |a: &str, b: &str| {
        let stained = |color: &str| match color {
            "plain" => block("glass"),
            color => block_with("stained_glass", &[("color", color)]),
        };
        let blocks = [(A, stained(a)), (B, stained(b))];
        let meshes = neighborhood(&blocks, |_| OPEN_SKY).meshes(fixture());
        [Render::Opaque, Render::Cutout, Render::Translucent].map(|r| faces(meshes.get(r)))
    };
    let red = "fixture:red_glass";
    let blue = "fixture:blue_glass";
    assert_eq!(split(red, red), [0, 0, 10], "one color: one pane");
    assert_eq!(split(red, blue), [0, 0, 12], "two colors: a seam");
    assert_eq!(split("plain", red), [0, 0, 12], "plain and stained");
}

/// See-through blocks cast no ambient occlusion and don't hide light
/// from a corner: a floor beside and under them is shaded exactly as
/// it would be with nothing there. An opaque block in the same places
/// does shade it.
#[test]
fn see_through_blocks_cast_no_shadow_on_corners() {
    let floor: Vec<_> = (4..7)
        .flat_map(|x| (4..7).map(move |z| (IVec3::new(x, 4, z), block("stone"))))
        .collect();
    let light = |p: IVec3| Light::new((p.x + 2 * p.z + p.y) as u8 % 16, [0; 3]);
    let top = |extra: &[(IVec3, BlockState)]| {
        let blocks: Vec<_> = floor.iter().chain(extra).copied().collect();
        let mesh = neighborhood(&blocks, light).meshes(fixture()).opaque;
        shading(&mesh, A - IVec3::Y, IVec3::Y)
    };
    let bare = top(&[]);
    for name in ["leaves", "glass", "water", "tuft"] {
        let around = [A, A + IVec3::X, A + IVec3::Z, A + IVec3::ONE.with_y(0)];
        let around = around.map(|p| (p, block(name)));
        assert_eq!(top(&around), bare, "{name} over and beside");
        assert!(!fixture().state(block(name)).is_opaque(), "{name}");
    }
    let stone = [(A + IVec3::X, block("stone"))];
    assert_ne!(top(&stone).occlusion, bare.occlusion);
}

/// A plant is four faces inside its block, lit by its own voxel, and
/// it covers no side, so it hides nothing around it and nothing hides
/// it.
#[test]
fn plants_are_crossed_quads_that_hide_nothing() {
    assert_eq!(split(&[(A, "tuft")]), [0, 4, 0]);
    assert_eq!(split(&[(A, "tuft"), (B, "stone")]), [6, 4, 0]);
    let below = A - IVec3::Y;
    assert_eq!(split(&[(A, "tuft"), (below, "soil")]), [6, 4, 0]);
    let blocks = [(A, block("tuft"))];
    let light = |p: IVec3| Light::new(if p == A { 9 } else { 15 }, [0; 3]);
    let meshes = neighborhood(&blocks, light).meshes(fixture());
    let Some(VertexAttributeValues::Uint32x4(lights)) = meshes.cutout.attribute(ATTRIBUTE_LIGHT)
    else {
        panic!("no light attribute");
    };
    let nine = (9.0 * LEVEL_STEP).round() as u8;
    for light in lights {
        assert!(light.iter().all(|c| c.to_le_bytes()[0] == nine));
    }
}

/// A double-sided block's back faces are its front faces turned round:
/// the same corners, wound
/// the other way, facing the other way, each corner with the front's
/// light and occlusion. So the underside of water's surface is lit as
/// its top is.
#[test]
fn back_faces_mirror_the_front() {
    let blocks = [(A, block("water")), (A - IVec3::X, block("stone"))];
    let light = |p: IVec3| Light::new((p.x + 2 * p.z + 3 * p.y) as u8 % 16, [0; 3]);
    let meshes = neighborhood(&blocks, light).meshes(fixture());
    let mesh = &meshes.translucent;
    let positions = vec3s(mesh, Mesh::ATTRIBUTE_POSITION);
    let normals = vec3s(mesh, Mesh::ATTRIBUTE_NORMAL);
    let corners = vec2s(mesh, ATTRIBUTE_CORNER);
    let Some(VertexAttributeValues::Uint32x4(lights)) = mesh.attribute(ATTRIBUTE_LIGHT) else {
        panic!("no light attribute");
    };
    let faces = faces_of(mesh);
    // The light and occlusion each vertex gets, blended to its corner.
    let at = |i: usize| {
        let corner = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y]
            .iter()
            .position(|c| *c == corners[i])
            .unwrap();
        let occlusion = faces[i][1].to_le_bytes()[corner];
        (lights[i][corner], occlusion)
    };
    assert_eq!(positions.len(), 10 * 4, "five faces, front and back");
    for face in positions.chunks(8).enumerate().map(|(n, _)| n * 8) {
        let (front, back) = (face, face + 4);
        assert_eq!(normals[back], -normals[front]);
        let wound =
            |i: usize| (positions[i + 1] - positions[i]).cross(positions[i + 2] - positions[i]);
        assert!(wound(back).dot(normals[back]) > 0.0, "counter-clockwise");
        for i in 0..4 {
            let twin = (0..4)
                .map(|j| back + j)
                .find(|&j| positions[j] == positions[front + i])
                .expect("the back has the front's corners");
            assert_eq!(at(twin), at(front + i));
        }
    }
}

/// Faces that all lie in one plane, like open water's surface (front
/// and back), never need sorting; faces in two planes do.
#[test]
fn only_faces_in_several_planes_need_sorting() {
    let needs = |blocks: &[(IVec3, &str)]| {
        let blocks: Vec<_> = blocks.iter().map(|&(p, b)| (p, block(b))).collect();
        // Stone all around below and beside, so only tops show.
        let ground = |p: IVec3| {
            let found = blocks.iter().find(|(q, _)| *q == p).map(|(_, b)| *b);
            let state = found.unwrap_or(if p.y < 5 || p.x < 2 || p.x > 6 || p.z < 2 || p.z > 6 {
                block("stone")
            } else {
                BlockState::AIR
            });
            let (state, fluid) = split_fluid(fixture(), state);
            (state, OPEN_SKY, fluid)
        };
        Neighborhood::with_fluid(ground)
            .meshes(fixture())
            .translucent_faces
            .needs_sorting()
    };
    let sheet: Vec<_> = (2..=6)
        .flat_map(|x| (2..=6).map(move |z| (IVec3::new(x, 5, z), "water")))
        .collect();
    assert!(!needs(&sheet));
    let mut deeper = sheet.clone();
    deeper[0].0.y = 6;
    assert!(needs(&deeper));
    assert!(needs(&[(A, "glass")]));
}

/// Faces facing the same way in different planes, like two water
/// surfaces at different heights, need sorting too.
#[test]
fn parallel_planes_need_sorting() {
    let face = |y: f32, first: u32| SortFace {
        center: Vec3::new(0.5, y, 0.5),
        sort_at: Vec3::new(0.5, y, 0.5),
        normal: Vec3::Y,
        first,
        indices: &[0, 1, 2, 0, 2, 3],
    };
    assert!(!TranslucentFaces::new(vec![face(5.0, 0), face(5.0, 4)], 8).needs_sorting());
    assert!(TranslucentFaces::new(vec![face(5.0, 0), face(7.0, 4)], 8).needs_sorting());
    // A face and its back share their plane.
    assert_eq!(either_way(Vec3::NEG_Y), Vec3::Y);
    assert_eq!(
        either_way(Vec3::new(-1.0, 0.0, 1.0)),
        Vec3::new(1.0, 0.0, -1.0)
    );
}

/// Back faces are flagged for the shader to draw a hair farther away;
/// front faces aren't, and the flag leaves the layer as it was. Glass,
/// not double-sided, has no backs.
#[test]
fn back_faces_are_flagged() {
    let glass = neighborhood(&[(A, block("glass"))], |_| OPEN_SKY).meshes(fixture());
    assert!(
        faces_of(&glass.translucent)
            .iter()
            .all(|f| f[0] & BACK_FACE == 0)
    );
    for name in ["water", "lava"] {
        let meshes = neighborhood(&[(A, block(name))], |_| OPEN_SKY).meshes(fixture());
        let mesh = if name == "lava" {
            meshes.opaque
        } else {
            meshes.translucent
        };
        let faces = faces_of(&mesh);
        let layer = fixture().state(block(name)).faces[0].layer;
        for (n, quad) in faces.chunks(4).enumerate() {
            let back = n % 2 == 1;
            assert_eq!(quad[0][0] & BACK_FACE != 0, back, "{name} face {n}");
            // (Falling, it also has flow bits; see `meshing::scroll`.)
            assert_eq!(quad[0][0] & TEXTURE_BITS, layer);
        }
    }
}

/// From inside water, its back face against glass sorts after the
/// glass's front face in the same plane: the water blends over the
/// glass, as it's nearer.
#[test]
fn backs_sort_nearer_than_faces_in_their_plane() {
    let blocks = [(A, block("glass")), (B, block("water"))];
    let meshes = neighborhood(&blocks, |_| OPEN_SKY).meshes(fixture());
    let normals = vec3s(&meshes.translucent, Mesh::ATTRIBUTE_NORMAL);
    let positions = vec3s(&meshes.translucent, Mesh::ATTRIBUTE_POSITION);
    let faces = faces_of(&meshes.translucent);
    // In the water, looking at the glass (west, -X).
    let eye = B.as_vec3() + Vec3::new(0.8, 0.5, 0.5);
    let order: Vec<usize> = meshes.translucent_faces.indices_from(eye).iter().collect();
    let at = |pick: &dyn Fn(usize) -> bool| order.chunks(6).position(|quad| pick(quad[0])).unwrap();
    let plane = |i: usize| (positions[i].x - B.x as f32).abs() < 1e-6;
    let glass_front = at(&|i| plane(i) && normals[i] == Vec3::X && faces[i][0] & BACK_FACE == 0);
    let water_back = at(&|i| plane(i) && normals[i] == Vec3::X && faces[i][0] & BACK_FACE != 0);
    assert!(glass_front < water_back, "{glass_front} vs {water_back}");
}

/// Translucent faces sort farthest first from the eye, as whole faces.
#[test]
fn translucent_faces_sort_back_to_front() {
    let blocks = [
        (A, block("glass")),
        (A + IVec3::new(0, 0, 3), block("glass")),
    ];
    let meshes = neighborhood(&blocks, |_| OPEN_SKY).meshes(fixture());
    let positions = vec3s(&meshes.translucent, Mesh::ATTRIBUTE_POSITION);
    let center = |quad: &[u32]| {
        quad.iter().map(|&i| positions[i as usize]).sum::<Vec3>() / quad.len() as f32
    };
    for eye in [
        Vec3::new(5.5, 6.0, 20.0),
        Vec3::new(5.5, 6.0, -10.0),
        Vec3::splat(6.0),
    ] {
        let indices = meshes.translucent_faces.indices_from(eye);
        assert!(
            matches!(indices, Indices::U16(_)),
            "few vertices, small indices"
        );
        let indices: Vec<u32> = indices.iter().map(|i| i as u32).collect();
        assert_eq!(indices.len(), 12 * 6);
        let distances: Vec<f32> = indices
            .chunks(6)
            .map(|quad| {
                // Two triangles of one face: 0 1 2, 0 2 3.
                assert_eq!((quad[0], quad[2]), (quad[3], quad[4]));
                center(&[quad[0], quad[1], quad[2], quad[5]]).distance(eye)
            })
            .collect();
        // Back faces sort from a little inside their block.
        assert!(
            distances.is_sorted_by(|a, b| *a >= b - 0.02),
            "{eye}: {distances:?}"
        );
    }
}

/// A fluid's top is shaded by the light above it, lowered or not: water
/// dims the light in its own voxel, so a top shaded from there would
/// darken the moment the surface dropped a step below full. Under a solid
/// block a lowered top falls back to its own voxel.
#[test]
fn a_lowered_top_is_shaded_from_above() {
    // Sky 15 above the water, and in it too unless it's full: 13 there, as
    // water's light filter leaves it.
    let light = |pos: IVec3, amount: u16| {
        let dimmed = pos.y <= A.y && amount == FULL_FLUID;
        Light::new(if dimmed { 13 } else { 15 }, [0, 0, 0])
    };
    let top_light = |amount: u16, above: &str| {
        let mesh = Neighborhood::with_fluid(|pos| {
            let block = if pos == A + IVec3::Y && above != "air" {
                block(above)
            } else {
                BlockState::AIR
            };
            let fluid = (pos == A)
                .then(|| VoxelFluid::of(self::block("water"), amount))
                .flatten();
            (block, light(pos, amount), fluid)
        })
        .meshes(fixture())
        .translucent;
        let normals = vec3s(&mesh, Mesh::ATTRIBUTE_NORMAL);
        let Some(VertexAttributeValues::Uint32x4(lights)) = mesh.attribute(ATTRIBUTE_LIGHT) else {
            panic!("no light attribute");
        };
        let up = normals
            .iter()
            .position(|&n| n == Vec3::Y)
            .expect("a top facing up");
        lights[up].map(|corner| corner.to_le_bytes()[0])
    };
    let sky = |level: f32| [(level * LEVEL_STEP).round() as u8; 4];
    assert_eq!(top_light(FULL_FLUID, "air"), sky(15.0), "full");
    assert_eq!(
        top_light(FULL_FLUID * 15 / 16, "air"),
        sky(15.0),
        "a step down"
    );
    assert_eq!(top_light(FULL_FLUID / 2, "air"), sky(15.0), "half");
    // Its own voxel, less the level half a voxel of water dims a face by,
    // blended at each corner with the three voxels of air around it.
    assert_eq!(
        top_light(FULL_FLUID / 2, "stone"),
        sky((14.0 + 3.0 * 15.0) / 4.0),
        "under stone"
    );
}

/// The light a face is shaded with, by the first vertex facing `normal`
/// in `mesh`.
fn face_light(mesh: &Mesh, normal: Vec3) -> [u8; 4] {
    let normals = vec3s(mesh, Mesh::ATTRIBUTE_NORMAL);
    let Some(VertexAttributeValues::Uint32x4(lights)) = mesh.attribute(ATTRIBUTE_LIGHT) else {
        panic!("no light attribute");
    };
    let at = normals
        .iter()
        .position(|&n| n == normal)
        .expect("a face that way");
    lights[at].map(|corner| corner.to_le_bytes()[0])
}

/// A floor under water that doesn't fill its voxel is shaded as dim as the
/// water over it is deep: under a voxel nearly full as under a full one
/// (so the floor doesn't brighten the moment a pool drops a step), under
/// half a voxel a level brighter, and under a film as the open air. The
/// water's voxel is lit as the light engine lights it: dimmed by water's
/// filter when full, and as the air above when not.
#[test]
fn a_floor_under_part_full_water_is_shaded_by_its_depth() {
    let floor_light = |amount: u16| {
        let mesh = Neighborhood::with_fluid(|pos| {
            let block = if pos == A - IVec3::Y {
                block("stone")
            } else {
                BlockState::AIR
            };
            let water = pos.y == A.y;
            let dimmed = water && amount == FULL_FLUID;
            let light = Light::new(if dimmed { 13 } else { 15 }, [0, 0, 0]);
            let fluid = water
                .then(|| VoxelFluid::of(self::block("water"), amount))
                .flatten();
            (block, light, fluid)
        })
        .meshes(fixture())
        .opaque;
        face_light(&mesh, Vec3::Y)
    };
    let sky = |level: f32| [(level * LEVEL_STEP).round() as u8; 4];
    assert_eq!(floor_light(FULL_FLUID), sky(13.0), "full");
    assert_eq!(floor_light(FULL_FLUID * 15 / 16), sky(13.0), "a step down");
    assert_eq!(floor_light(FULL_FLUID / 2), sky(14.0), "half");
    assert_eq!(floor_light(FULL_FLUID / 16), sky(15.0), "a film");
}

/// A plant standing in a film of water is shaded as its voxel is lit, not
/// dimmed by the water around its foot, as on dry ground.
#[test]
fn a_plant_in_a_film_is_shaded_as_on_dry_ground() {
    let plant_light = |amount: u16| {
        let mesh = Neighborhood::with_fluid(|pos| {
            let block = if pos == A {
                block("tuft")
            } else {
                BlockState::AIR
            };
            let fluid = (pos.y == A.y)
                .then(|| VoxelFluid::of(self::block("water"), amount))
                .flatten();
            (block, Light::new(15, [0, 0, 0]), fluid)
        })
        .meshes(fixture())
        .cutout;
        let Some(VertexAttributeValues::Uint32x4(lights)) = mesh.attribute(ATTRIBUTE_LIGHT) else {
            panic!("no light attribute");
        };
        lights[0].map(|corner| corner.to_le_bytes()[0])
    };
    assert_eq!(plant_light(FULL_FLUID / 16), plant_light(0));
}

/// Each quad's triangles, front and back, split it along its corners 0-2
/// diagonal, which untwisting the light relies on: at points across each
/// triangle, the light interpolated between its vertices' own corners,
/// untwisted, is the bilinear blend of the face's four corners.
#[test]
fn quads_split_along_the_diagonal_untwisting_expects() {
    let blocks = [
        (A, block("water")),
        (B, block("glass")),
        (A - IVec3::Y, block("stone")),
    ];
    let light = |p: IVec3| Light::new((p.x * 5 + 2 * p.z + 3 * p.y) as u8 % 16, [0; 3]);
    let meshes = neighborhood(&blocks, light).meshes(fixture());
    let mut checked = 0;
    for mesh in [&meshes.opaque, &meshes.translucent] {
        let corners = vec2s(mesh, ATTRIBUTE_CORNER);
        let Some(VertexAttributeValues::Uint32x4(lights)) = mesh.attribute(ATTRIBUTE_LIGHT) else {
            panic!("no light attribute");
        };
        let Some(VertexAttributeValues::Uint32x4(packed)) = mesh.attribute(ATTRIBUTE_PACKED) else {
            panic!("no vertices");
        };
        let vertices: Vec<_> = packed.iter().map(|w| packed::Vertex::unpack(*w)).collect();
        let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
        for triangle in indices.chunks(3) {
            let sky = |i: usize| f32::from(vertices[i].light[0]);
            let twist = f32::from(vertices[triangle[0]].light_twist[0]);
            let four = lights[triangle[0]].map(|c| f32::from(c.to_le_bytes()[0]));
            let bilinear = |at: Vec2| {
                let bottom = four[0] + (four[1] - four[0]) * at.x;
                let top = four[3] + (four[2] - four[3]) * at.x;
                bottom + (top - bottom) * at.y
            };
            for weights in [
                [1.0, 1.0, 1.0],
                [4.0, 1.0, 1.0],
                [1.0, 4.0, 1.0],
                [1.0, 1.0, 4.0],
            ] {
                let total: f32 = weights.iter().sum();
                let w = weights.map(|w| w / total);
                let at: Vec2 = (0..3).map(|k| corners[triangle[k]] * w[k]).sum();
                let interpolated: f32 = (0..3).map(|k| sky(triangle[k]) * w[k]).sum();
                let blended = packed::untwist(interpolated, twist, at);
                assert!(
                    (blended - bilinear(at)).abs() < 1e-3,
                    "{at}: {blended} vs {}",
                    bilinear(at)
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 20, "{checked} triangles");
}

/// A mesh's bounds, which culling goes by (it has no positions Bevy could
/// find them from), hold exactly its faces, chunk-local: a slab off the
/// origin, and a fluid at its height.
#[test]
fn meshes_carry_their_bounds() {
    let bounds = |mesh: &Mesh| {
        let aabb = mesh.final_aabb.expect("no bounds");
        (Vec3::from(aabb.min), Vec3::from(aabb.max))
    };
    let at = IVec3::new(2, 3, 4);
    let slab = neighborhood(&[(at, block("slab(stone)"))], |_| OPEN_SKY).mesh(fixture());
    assert_eq!(
        bounds(&slab),
        (Vec3::new(2.0, 3.0, 4.0), Vec3::new(3.0, 3.5, 5.0))
    );

    let half = fluid_mesh(&[(at, "water", Some(FULL_FLUID / 2))]);
    let (min, max) = bounds(&half);
    let positions = vec3s(&half, Mesh::ATTRIBUTE_POSITION);
    let lowest = positions.iter().fold(Vec3::MAX, |a, &b| a.min(b));
    let highest = positions.iter().fold(Vec3::MIN, |a, &b| a.max(b));
    assert!(
        min.distance(lowest) < 1e-4 && max.distance(highest) < 1e-4,
        "{min} {max}"
    );
    assert!(max.y < at.y as f32 + 0.75, "the fluid's height: {max}");
    assert!(
        Neighborhood::from_fn(|_| (BlockState::AIR, OPEN_SKY))
            .mesh(fixture())
            .final_aabb
            .is_none()
    );
}

/// Indices are 16-bit while every vertex fits, and 32-bit past that, the
/// same when a translucent mesh's faces are put in order.
#[test]
fn indices_widen_past_16_bits_of_vertices() {
    let list: Vec<u32> = vec![0, 1, 2, 65_535];
    assert!(matches!(indices(list.clone(), 1 << 16), Indices::U16(_)));
    let wide = indices(vec![0, 1, 2, 65_536], (1 << 16) + 1);
    assert!(matches!(wide, Indices::U32(_)));
    assert_eq!(wide.iter().collect::<Vec<_>>(), [0, 1, 2, 65_536]);
    let face = |first: u32, y: f32| SortFace {
        center: Vec3::new(0.5, y, 0.5),
        sort_at: Vec3::new(0.5, y, 0.5),
        normal: Vec3::Y,
        first,
        indices: &[0, 1, 2, 0, 2, 3],
    };
    let faces = |vertices| TranslucentFaces::new(vec![face(0, 5.0), face(69_996, 7.0)], vertices);
    let sorted = faces(70_000).indices_from(Vec3::ZERO);
    assert!(matches!(sorted, Indices::U32(_)));
    assert_eq!(sorted.iter().next(), Some(69_996), "the farther face first");
    assert!(matches!(faces(8).indices_from(Vec3::ZERO), Indices::U16(_)));
}

/// A part drawn by its neighbours is meshed, at its own place in the
/// block, only where the block next to it matches: a `lamp`'s part, a
/// face halfway up the block, is there with a post east of it.
#[test]
fn parts_are_meshed_where_their_neighbours_match() {
    let content = defaria_core::content::test_mod(&[
        (
            "models/middle.json5",
            r#"{ slots: { all: null }, faces: [{ texture: "all", vertices: [
                { pos: [0, 0.5, 1], uv: [0, 1] }, { pos: [1, 0.5, 1], uv: [1, 1] },
                { pos: [1, 0.5, 0], uv: [1, 0] }, { pos: [0, 0.5, 0], uv: [0, 0] } ] }] }"#,
        ),
        (
            "blocks/post.json5",
            r#"{ model: "quad", textures: { all: "a" } }"#,
        ),
        (
            "blocks/lamp.json5",
            r#"{ model: "quad", textures: { all: "a" },
                 parts: [{ model: "middle", next: { east: { block: "post" } } }] }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let lamp = content.default_state("test:lamp").unwrap();
    let post = content.default_state("test:post").unwrap();
    let mut chunk = Chunk::default();
    chunk.set(2, 3, 4, lamp);
    let halfway = |chunk: &Chunk| {
        vec3s(&chunk_mesh(chunk, &content, air), Mesh::ATTRIBUTE_POSITION)
            .iter()
            .filter(|p| p.y == 3.5)
            .count()
    };
    assert_eq!(halfway(&chunk), 0);
    chunk.set(3, 3, 4, post);
    assert_eq!(halfway(&chunk), 4);
}

/// A part drawn by its neighbours is meshed where the block next to it
/// matches: a wire on the floor joined up to a wire on the floor above
/// rises through the middle of its voxel (its core's 6 faces and the
/// riser's 5), and joined up to one on a wall climbs that wall (its
/// core's and the climb's 10). The wire above draws its core, and on the
/// wall an arm down to meet the climb.
#[test]
fn parts_are_drawn_by_their_neighbours() {
    let wire = |values: &[(&str, &str)]| fixture().block_state("fixture:wire", values).unwrap();
    let below = wire(&[("on", "down"), ("up", "true")]);
    let cutout = |above: BlockState| {
        let meshes =
            neighborhood(&[(A, below), (A + IVec3::Y, above)], |_| OPEN_SKY).meshes(fixture());
        faces(meshes.get(Render::Cutout))
    };
    assert_eq!(cutout(wire(&[("on", "down"), ("down", "true")])), 6 + 5 + 6);
    assert_eq!(
        cutout(wire(&[("on", "north"), ("down", "true")])),
        6 + 10 + 6 + 5
    );
}

/// A wire beside one resting on a surface that wins (a wall wire beside
/// a floor wire) goes over to it instead of reaching out along its own:
/// down the wall, along the floor to its middle and on to the side.
#[test]
fn wires_go_over_to_the_surface_that_wins() {
    let wire = |values: &[(&str, &str)]| fixture().block_state("fixture:wire", values).unwrap();
    let wall = wire(&[("on", "north"), ("east", "true")]);
    let floor = wire(&[("on", "down"), ("west", "true")]);
    let cutout = |east: BlockState| {
        let meshes =
            neighborhood(&[(A, wall), (A + IVec3::X, east)], |_| OPEN_SKY).meshes(fixture());
        faces(meshes.get(Render::Cutout))
    };
    // Beside another wall wire: its core and an arm, and the other's.
    let along = wire(&[("on", "north"), ("west", "true")]);
    assert_eq!(cutout(along), 2 * (6 + 5));
    // Beside a floor wire: its core, then an arm down the wall, the core
    // on the floor and two arms on it, then the floor wire's core and arm.
    assert_eq!(cutout(floor), 6 + 5 + 6 + 5 + 5 + 6 + 5);
}

/// Each quad's corners and whether its first vertex says it's lit from
/// the voxel in front of it.
fn lit_from_front(mesh: &Mesh) -> Vec<(Vec<Vec3>, bool)> {
    let Some(VertexAttributeValues::Uint32x4(words)) = mesh.attribute(ATTRIBUTE_PACKED) else {
        panic!("packed vertices");
    };
    let positions = vec3s(mesh, Mesh::ATTRIBUTE_POSITION);
    positions
        .chunks(4)
        .zip(words.chunks(4))
        .map(|(quad, words)| {
            (
                quad.to_vec(),
                packed::Vertex::unpack(words[0]).lit_from_front,
            )
        })
        .collect()
}

/// A face on its block's boundary is flagged lit from the voxel in front
/// of it, as the mesher shades it, and one inside its voxel (a bottom
/// slab's top) isn't, so the shader's dynamic lights read the same voxel
/// for it as the baked light came from.
#[test]
fn faces_say_which_voxel_lights_them() {
    let mut chunk = Chunk::default();
    chunk.set(5, 5, 5, block("stone"));
    chunk.set(8, 5, 5, block_with("slab(stone)", &[("half", "bottom")]));
    let quads = lit_from_front(&mesh(&chunk, air));
    assert_eq!(quads.len(), 12);
    for (quad, front) in quads {
        let slab_top = quad.iter().all(|p| p.y == 5.5);
        assert_eq!(front, !slab_top, "{quad:?}");
    }
}

/// Block vertices and their signed heights over the fluid planes.
fn block_vertices(mesh: &Mesh) -> Vec<(Vec3, Vec3, packed::Vertex, Vec2)> {
    let Some(VertexAttributeValues::Uint32x4(words)) = mesh.attribute(ATTRIBUTE_PACKED) else {
        panic!("packed vertices");
    };
    let Some(VertexAttributeValues::Snorm16x2(heights)) = mesh.attribute(ATTRIBUTE_FLOW) else {
        panic!("missing heights");
    };
    let normals = vec3s(mesh, Mesh::ATTRIBUTE_NORMAL);
    positions(mesh)
        .into_iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let v = packed::Vertex::unpack(words[i]);
            let gaps = Vec2::from(heights[i].map(|h| 2.0 * h as f32 / i16::MAX as f32));
            (!v.wrapped).then_some((p, normals[i], v, gaps))
        })
        .collect()
}

/// Three different stone heights: above an eighth of a voxel, flush
/// with it, and below it. The air can be across three chunk boundaries.
#[test]
fn loose_stones_take_light_above_opaque_fluid() {
    let air = Light::new(14, [12, 8, 3]);
    for at in [A, IVec3::splat(CHUNK_SIZE as i32 - 1)] {
        let mut pool = Chunk::default();
        pool.set_at(at - IVec3::Y, block("stone"));
        pool.set_at(at, block("loose_stone"));
        pool.set_fluid_at(at, VoxelFluid::of(block("oil"), FULL_FLUID / 8), FULL_FLUID);
        let empty = Chunk::default();
        let mut light = ChunkLight::default();
        for (x, y, z) in Chunk::positions() {
            if y > at.y as usize {
                light.set_at(IVec3::new(x as i32, y as i32, z as i32), air);
            }
        }
        let above = ChunkLight::uniform(air);
        let mesh = Neighborhood::gather(|offset| {
            Some((
                if offset == IVec3::ZERO { &pool } else { &empty },
                if offset.y > 0 { &above } else { &light },
            ))
        })
        .mesh(fixture());
        let mut tops = 0;
        let mut crossing = 0;
        for (p, normal, vertex, gaps) in block_vertices(&mesh) {
            if vertex.voxel != at.as_uvec3() {
                continue;
            }
            let height = p.y - at.y as f32 - 0.125;
            if normal == Vec3::Y {
                let expected = if height >= 0.0 {
                    [238, 204, 136, 51]
                } else {
                    [0; 4]
                };
                assert_eq!(vertex.light, expected, "{p}");
                // Even a light inside this voxel must not reach a buried top.
                assert!((gaps - Vec2::splat(height)).abs().max_element() < 0.0001);
                assert_eq!(
                    vertex.openings & packed::ABOVE != 0,
                    height >= 0.0,
                    "held light at {p}"
                );
                tops += 1;
            } else if normal.y == 0.0 && vertex.openings & packed::ABOVE != 0 {
                // Both ends of the side carry the same air light. The
                // shader cuts it off where the height changes sign.
                assert_eq!(vertex.light, [238, 204, 136, 51]);
                assert!((gaps.x - height).abs() < 0.0001);
                crossing += 1;
            }
        }
        assert_eq!(tops, 16);
        assert_eq!(crossing, 32);
    }
}

/// A plant's angled quads take their own voxel's light unless the fluid
/// blocks it and supplies none of its own.
#[test]
fn only_dark_opaque_fluid_moves_plants_light_above_it() {
    for fluid in [None, Some("water"), Some("lava"), Some("oil")] {
        let mesh = Neighborhood::with_fluid(|pos| {
            if pos == A {
                let film = fluid.and_then(|name| VoxelFluid::of(block(name), FULL_FLUID / 8));
                (block("tuft"), Light::new(0, [15, 10, 4]), film)
            } else if pos == A - IVec3::Y {
                (block("stone"), Light::DARK, None)
            } else {
                (BlockState::AIR, OPEN_SKY, None)
            }
        })
        .meshes(fixture())
        .cutout;
        let expected = if fluid == Some("oil") {
            FULL
        } else {
            [0, 255, 170, 68]
        };
        assert!(mesh.count_vertices() > 0);
        for (_, _, v, _) in block_vertices(&mesh) {
            assert_eq!(v.light, expected, "{fluid:?}");
        }
    }
}

/// A plant crosses the fluid's diagonal. Its ends are high but its
/// middle is exposed down to 1/8, or the reverse for a ridge.
#[test]
fn the_oil_line_follows_both_triangles_across_a_plant() {
    for valley in [true, false] {
        let mesh = Neighborhood::with_fluid(|p| {
            let at = p - A;
            if at.y == 0 {
                let high = (at.x == at.z && at.x != 0) == valley;
                let amount = if high { FULL_FLUID } else { FULL_FLUID / 8 };
                let plant = if p == A {
                    block("tuft")
                } else {
                    BlockState::AIR
                };
                (plant, Light::DARK, VoxelFluid::of(block("oil"), amount))
            } else if at.y < 0 {
                (block("stone"), Light::DARK, None)
            } else {
                (BlockState::AIR, OPEN_SKY, None)
            }
        })
        .meshes(fixture())
        .cutout;
        // Interpolate across the plant's first quad, on either side of
        // the fluid diagonal as well as right on it.
        let vertices = block_vertices(&mesh);
        for t in [0.25, 0.5, 0.75] {
            let gaps = vertices[0].3.lerp(vertices[2].3, t);
            let local = vertices[0].0.lerp(vertices[2].0, t) - A.as_vec3();
            let height = local.y
                - if local.x + local.z > 1.0 {
                    gaps.y
                } else {
                    gaps.x
                };
            let expected = match (valley, t == 0.5) {
                (true, true) => 0.125,
                (false, true) => 1.0,
                (true, false) => 0.234375,
                (false, false) => 0.890625,
            };
            assert!((height - expected).abs() < 0.0001, "{height} at {t}");
        }
    }
}

/// A bottom slab is lit but seals its underside. The air beside the
/// plant lights it even with a dark pocket open on the opposite side.
#[test]
fn oil_under_a_roof_takes_light_from_open_sides() {
    for (i, side) in SIDES.into_iter().enumerate() {
        for (open, opposite, pocket) in [
            (false, false, false),
            (true, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let mesh = Neighborhood::with_fluid(|p| {
                if p == A {
                    (
                        block("tuft"),
                        Light::DARK,
                        VoxelFluid::of(block("oil"), FULL_FLUID / 8),
                    )
                } else if p == A + IVec3::Y {
                    if pocket {
                        (BlockState::AIR, Light::DARK, None)
                    } else {
                        (block("slab(stone)"), OPEN_SKY, None)
                    }
                } else if open && p == A + side {
                    (BlockState::AIR, OPEN_SKY, None)
                } else if opposite && p == A - side {
                    (BlockState::AIR, Light::DARK, None)
                } else {
                    (block("stone"), Light::DARK, None)
                }
            })
            .meshes(fixture())
            .cutout;
            let vertices = block_vertices(&mesh);
            let v = vertices[0].2;
            assert_eq!(v.light, if open { FULL } else { [0; 4] });
            // Even when sealed, a light inside the cell must stop at
            // the surface on both triangles of the film.
            if !open {
                for (p, _, _, gaps) in vertices {
                    let expected = Vec2::splat(p.y - A.y as f32 - 0.125);
                    assert!((gaps - expected).abs().max_element() < 0.0001);
                }
            }
            let mut mask = if open { 1 << i } else { 0 };
            if opposite {
                mask |= 1 << (i ^ 1);
            }
            if pocket {
                mask |= packed::ABOVE;
            }
            assert_eq!(v.openings, mask);
        }
    }
}

/// The air, the sloping oil and the dry wall can all be in separate
/// chunks. Both triangles of the wall must cut off at the near edge.
#[test]
fn a_dry_wall_takes_light_above_the_oil_in_front() {
    for side in SIDES {
        check_dry_wall(side, block("stone").into());
        check_dry_wall(side, double_slab());
    }
}

fn check_dry_wall(side: IVec3, voxel: VoxelBlock) {
    let state = fixture().voxel_state(voxel).unwrap();
    let edge = CHUNK_SIZE as i32 - 1;
    let wall = IVec3::splat(edge) + side.min(IVec3::ZERO) * edge;
    let front = wall + side;
    let along = IVec3::new(side.z.abs(), 0, side.x.abs());
    let scene = Neighborhood::with_fluid(|p| {
        if p == wall {
            (state, Light::DARK, None)
        } else if p == front + side {
            // Raise only the far edge. Sampling it would hide exposed stone.
            (
                BlockState::AIR,
                Light::DARK,
                VoxelFluid::of(block("oil"), FULL_FLUID),
            )
        } else if p == front || p == front + along {
            let depth = if p == front { 1 } else { 3 };
            (
                BlockState::AIR,
                Light::DARK,
                VoxelFluid::of(block("oil"), FULL_FLUID * depth / 8),
            )
        } else if p == front + IVec3::Y {
            (BlockState::AIR, Light::new(15, [12, 8, 3]), None)
        } else {
            (block("stone"), Light::DARK, None)
        }
    });
    let mesh = match voxel {
        VoxelBlock::One(_) => scene,
        VoxelBlock::Halves(pair) => scene.with_halves(wall, pair),
    }
    .mesh(fixture());
    let mut seen = 0;
    for (p, normal, v, gaps) in block_vertices(&mesh) {
        if v.voxel == wall.as_uvec3() && normal == side.as_vec3() {
            let local = p - wall.as_vec3();
            let height = (1.0 + local.dot(along.as_vec3())) / 8.0;
            assert_eq!(v.light, [255, 204, 136, 51]);
            assert_eq!(v.openings, packed::ABOVE);
            assert!(v.lit_from_front);
            assert!((gaps - Vec2::splat(local.y - height)).abs().max_element() < 0.0001);
            seen += 1;
        }
    }
    assert_eq!(seen, 4 * voxel.parts().len());
}

/// A held light inside the oil voxel must not light the floor below
/// it. Only standing, opaque, non-emitting fluid needs the cutoff.
#[test]
fn the_floor_below_an_opaque_film_stays_dark() {
    let floor = A.with_y(CHUNK_SIZE as i32 - 1);
    for kind in ["oil", "water", "lava"] {
        let mesh = Neighborhood::with_fluid(|p| {
            if p == floor {
                (block("stone"), Light::DARK, None)
            } else if p == floor + IVec3::Y {
                (
                    BlockState::AIR,
                    Light::DARK,
                    VoxelFluid::of(block(kind), FULL_FLUID / 8),
                )
            } else {
                (BlockState::AIR, OPEN_SKY, None)
            }
        })
        .mesh(fixture());
        let mut seen = 0;
        for (_, normal, v, gaps) in block_vertices(&mesh) {
            if normal == Vec3::Y && v.voxel == floor.as_uvec3() {
                if kind == "oil" {
                    assert_eq!(v.light, [0; 4]);
                    assert!((gaps + Vec2::splat(0.125)).abs().max_element() < 0.0001);
                } else {
                    assert_eq!(gaps, Vec2::ZERO);
                }
                seen += 1;
            }
        }
        assert_eq!(seen, 4);
    }
}

/// A roofed film can see light past a thin fall at the end of the
/// ledge. Moving the wall onto a chunk boundary mustn't close that gap.
#[test]
fn a_wall_sees_light_past_a_fall_two_cells_away() {
    for x in [14, 15] {
        let wall = A.with_x(x);
        let mut chunks = [Chunk::filled(block("stone")), Chunk::filled(block("stone"))];
        let mut lights = [ChunkLight::default(), ChunkLight::default()];
        for dx in 1..=3 {
            let (coord, local) = ChunkCoord::split(wall + IVec3::X * dx);
            let chunk = &mut chunks[coord.0.x as usize];
            chunk.set_at(local, BlockState::AIR);
            if dx == 3 {
                lights[coord.0.x as usize].set_at(local, OPEN_SKY);
            } else {
                chunk.set_fluid_at(
                    local,
                    VoxelFluid::of(block("oil"), FULL_FLUID / 8),
                    FULL_FLUID,
                );
                if dx == 2 {
                    chunk.set_at(local - IVec3::Y, BlockState::AIR);
                }
            }
        }
        let around = |offset: IVec3| match offset {
            IVec3::ZERO => Some((&chunks[0], &lights[0])),
            IVec3::X => Some((&chunks[1], &lights[1])),
            _ => None,
        };
        let mut scene = Neighborhood::gather(around);
        scene.gather_falls(fixture(), around);
        let colors = shading(&scene.mesh(fixture()), wall, IVec3::X).light;
        // The bottom corners also sample the dark opening beneath the fall.
        assert!(colors.iter().all(|c| c[0] > 0), "x={x}: {colors:?}");
        assert_eq!(colors.iter().filter(|&&c| c == FULL).count(), 2);
    }
}

/// The outside of a wet slab follows the standing oil in front of it,
/// even when that oil is across a chunk edge. A thin fall stays open.
#[test]
fn a_vertical_slab_meets_oil_across_a_chunk_edge() {
    let at = A.with_x(CHUNK_SIZE as i32 - 1);
    for (wet, falling) in [(false, false), (true, false), (true, true)] {
        let mut scene = Neighborhood::with_fluid(|p| {
            if p == at {
                (
                    block("vertical_slab(stone)"),
                    Light::DARK,
                    VoxelFluid::of(block("oil"), FULL_FLUID / 8),
                )
            } else if wet && p == at + IVec3::X {
                (
                    BlockState::AIR,
                    Light::DARK,
                    VoxelFluid::of(block("oil"), FULL_FLUID / 8),
                )
            } else if p.y < at.y && !(falling && p.x == at.x + 1) {
                (block("stone"), Light::DARK, None)
            } else {
                (BlockState::AIR, OPEN_SKY, None)
            }
        });
        scene.find_falls(fixture());
        assert_eq!(
            scene.falls.get(&(at + IVec3::X)).is_some_and(Fall::is_thin),
            falling
        );
        let mesh = scene.mesh(fixture());
        let mut seen = 0;
        for (p, normal, v, gaps) in block_vertices(&mesh) {
            if v.voxel != at.as_uvec3() || normal != Vec3::X {
                continue;
            }
            assert!(v.lit_from_front);
            assert_eq!(v.openings & packed::ABOVE != 0, wet && !falling);
            if falling {
                assert_eq!(v.openings, 0);
                assert_eq!(gaps, Vec2::ZERO);
                assert_eq!(v.light, FULL);
            } else if wet {
                // Slab's 5/8 and neighbour's 1/8 average to 3/8.
                let h = p.y - at.y as f32 - 0.375;
                assert!((gaps.x - h).abs() < 0.0001);
                assert_eq!(v.light, FULL);
            }
            seen += 1;
        }
        assert_eq!(seen, 4);
    }
}

/// A slab separates the air on either side of its outer wall. Only
/// the roof over the pool in front should affect the exposed stone.
#[test]
fn the_wall_of_a_slab_uses_the_air_across_the_chunk_edge() {
    let at = A.with_x(CHUNK_SIZE as i32 - 1);
    let front = at + IVec3::X;
    for outside in [true, false] {
        let opening = if outside { front } else { at } + IVec3::Y;
        let mesh = Neighborhood::with_fluid(|p| {
            if p == at || p == front {
                let state = if p == at {
                    block_with("vertical_slab(stone)", &[("half", "east")])
                } else {
                    BlockState::AIR
                };
                (
                    state,
                    Light::DARK,
                    VoxelFluid::of(block("oil"), FULL_FLUID / 8),
                )
            } else if p == opening {
                (BlockState::AIR, OPEN_SKY, None)
            } else {
                (block("stone"), Light::DARK, None)
            }
        })
        .mesh(fixture());
        let mut seen = 0;
        for (_, normal, v, _) in block_vertices(&mesh) {
            if v.voxel == at.as_uvec3() && normal == Vec3::X {
                assert_eq!(v.light, if outside { FULL } else { [0; 4] });
                assert!(v.lit_from_front);
                assert_eq!(v.openings, if outside { packed::ABOVE } else { 0 });
                seen += 1;
            }
        }
        assert_eq!(seen, 4);
    }
}

/// A lamp shines through its own closed underside. That doesn't open
/// the ceiling to held lights or light the parts under the film.
#[test]
fn a_lamp_directly_over_a_film_lights_exposed_stones() {
    let mesh = Neighborhood::with_fluid(|p| {
        if p == A {
            (
                block("loose_stone"),
                Light::DARK,
                VoxelFluid::of(block("oil"), FULL_FLUID / 8),
            )
        } else if p == A + IVec3::Y {
            (block("lamp"), Light::DARK, None)
        } else {
            (block("stone"), Light::DARK, None)
        }
    })
    .mesh(fixture());
    let mut tops = 0;
    for (p, normal, v, _) in block_vertices(&mesh) {
        if v.voxel == A.as_uvec3() && normal == Vec3::Y {
            let exposed = p.y >= A.y as f32 + 0.125;
            assert_eq!(v.light, if exposed { [0, 238, 221, 188] } else { [0; 4] });
            assert_eq!(v.openings, 0);
            tops += 1;
        }
    }
    assert_eq!(tops, 16);
}

/// The baked ground models must match the image layers, even after an art
/// edit. Compare every exposed patch (a pixel across, an eighth high)
/// with the drawn faces, including the colour, winding and hidden bottoms.
#[test]
fn solid_ground_models_follow_their_tiles() {
    use crate::block_texture::tests::tiles_on_disk;
    use defaria_core::content::MODS_DIR;
    let content = Content::load(MODS_DIR);
    let tiles = tiles_on_disk(&content);
    let moss = content.default_state("defaria:velvet_moss").unwrap();
    let stick = content.default_state("defaria:loose_stick").unwrap();
    let layers = |name| content.texture(name).unwrap();
    let moss_layers = [
        (layers("defaria:velvet_moss_low"), 3),
        (layers("defaria:velvet_moss_mid"), 6),
        (layers("defaria:velvet_moss_top"), 8),
    ];
    let item = content.default_item("defaria:stick").unwrap();
    let stick_layer = [(content.item_state(item).unwrap().texture.unwrap(), 8)];
    for (block, layers) in [(moss, &moss_layers[..]), (stick, &stick_layer[..])] {
        let state = content.state(block);
        assert!(!state.double_sided);
        let pixel = |layer: u32, x: i32, z: i32| {
            let index = (z * 16 + x) as usize * 4;
            &tiles[layer as usize][index..index + 4]
        };
        let mut solid = HashMap::new();
        for &(layer, height) in layers {
            for z in 0..16 {
                for x in 0..16 {
                    let color = pixel(layer, x, z);
                    if color[3] >= 128 {
                        for y in 0..height {
                            solid.insert(IVec3::new(x, y, z), color);
                        }
                    }
                }
            }
        }
        let mut exposed = HashMap::new();
        for (&at, &color) in &solid {
            for side in Direction::ALL {
                let n = side.normal();
                if !solid.contains_key(&(at + n)) {
                    exposed.insert((at, n), color);
                }
            }
        }
        // Without merging, each column needs its top and one wall
        // for each lower neighbour, regardless of how tall that wall is.
        let unmerged = exposed
            .keys()
            .filter(|&&(at, n)| n != IVec3::NEG_Y && !solid.contains_key(&(at + IVec3::Y)))
            .count();
        for face in &state.faces {
            let n = face.normal.round().as_ivec3();
            assert_eq!(face.cull, (n == IVec3::NEG_Y).then_some(Direction::Down));
            let uv = face.vertices[0].uv * 16.;
            let color = pixel(face.layer, uv.x as i32, uv.y as i32);
            let mut lo = IVec3::MAX;
            let mut hi = IVec3::MIN;
            for v in &face.vertices {
                assert_eq!(v.uv * 16., uv);
                let p = v.pos * Vec3::new(16., 128., 16.);
                assert_eq!(p, p.round());
                lo = lo.min(p.as_ivec3());
                hi = hi.max(p.as_ivec3());
            }
            lo -= n.max(IVec3::ZERO);
            hi -= n.min(IVec3::ZERO);
            for x in lo.x..hi.x {
                for y in lo.y..hi.y {
                    for z in lo.z..hi.z {
                        let patch = (IVec3::new(x, y, z), n);
                        assert_eq!(exposed.remove(&patch), Some(color), "{patch:?}");
                    }
                }
            }
        }
        assert!(exposed.is_empty(), "missing {} patches", exposed.len());
        let floor = content.default_state("defaria:stone").unwrap();
        let ground = Neighborhood::with_steps(|pos| {
            let at = match pos {
                IVec3::ZERO => block,
                IVec3::NEG_Y => floor,
                _ => BlockState::AIR,
            };
            (at, OPEN_SKY, (None, 0))
        });
        let visible = faces(&ground.meshes(&content).cutout);
        assert_eq!(
            visible,
            state.faces.iter().filter(|f| f.cull.is_none()).count()
        );
        assert!(visible < unmerged, "merge neighbouring faces");
    }
}
