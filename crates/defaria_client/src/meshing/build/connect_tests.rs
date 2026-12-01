//! Connected textures in chunk meshes: each face's pieces, from the
//! blocks around it (see `meshing::connect`).

use super::decoded::ATTRIBUTE_PIECES;
use super::*;
use crate::meshing::connect::unpack;
use defaria_core::content::{Piece, block, block_with, fixture, test_mod};

use Piece::*;

/// The pieces of the face of the voxel at `pos` facing `normal`, in
/// `mesh` (the translucent one, for glass).
fn pieces_of(mesh: &Mesh, pos: IVec3, normal: IVec3) -> [Piece; 4] {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        panic!("no positions");
    };
    let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
    else {
        panic!("no normals");
    };
    let Some(VertexAttributeValues::Uint32(pieces)) = mesh.attribute(ATTRIBUTE_PIECES) else {
        panic!("no pieces");
    };
    let center = pos.as_vec3() + Vec3::splat(0.5) + normal.as_vec3() * 0.5;
    let first = (0..positions.len())
        .step_by(4)
        .find(|&i| {
            let middle = (Vec3::from(positions[i]) + Vec3::from(positions[i + 2])) / 2.0;
            Vec3::from(normals[i]) == normal.as_vec3() && middle.distance(center) < 1e-4
        })
        .unwrap_or_else(|| panic!("no face of {pos} facing {normal}"));
    unpack(pieces[first] as u16)
}

/// The translucent mesh of `blocks` in a chunk, air around them.
fn translucent(content: &Content, blocks: &[(IVec3, BlockState)]) -> Mesh {
    Neighborhood::from_fn(|pos| {
        let block = blocks
            .iter()
            .find(|(p, _)| *p == pos)
            .map_or(BlockState::AIR, |(_, b)| *b);
        (block, OPEN_SKY)
    })
    .meshes(content)
    .translucent
}

/// A wall of glass in the plane z = 5, `width` wide and `height` high,
/// its bottom left at (x, y), leaving out `holes`.
fn wall(x: i32, y: i32, width: i32, height: i32, holes: &[IVec3]) -> Vec<(IVec3, BlockState)> {
    let mut blocks = Vec::new();
    for dy in 0..height {
        for dx in 0..width {
            let pos = IVec3::new(x + dx, y + dy, 5);
            if !holes.contains(&pos) {
                blocks.push((pos, block("glass")));
            }
        }
    }
    blocks
}

const SOUTH: IVec3 = IVec3::Z;

/// A lone glass block shows its own look, frame all round, on every face.
#[test]
fn a_lone_block_shows_its_own_look() {
    let pos = IVec3::splat(5);
    let mesh = translucent(fixture(), &[(pos, block("glass"))]);
    for normal in Direction::ALL.map(Direction::normal) {
        assert_eq!(pieces_of(&mesh, pos, normal), [Outer; 4], "{normal}");
    }
}

/// In a wall of glass, a face joins those beside it in its plane: the
/// middle of the wall has no frame, its edges keep theirs only along the
/// wall's edge, and its corners round the corner.
#[test]
fn a_wall_joins_into_one_sheet() {
    let mesh = translucent(fixture(), &wall(4, 4, 3, 3, &[]));
    // The south face's texture is upright: right is +X, down is -Y.
    assert_eq!(pieces_of(&mesh, IVec3::new(5, 5, 5), SOUTH), [Middle; 4]);
    // Top left: framed above and on the left.
    assert_eq!(
        pieces_of(&mesh, IVec3::new(4, 6, 5), SOUTH),
        [Outer, Horizontal, Vertical, Middle]
    );
    // The middle of the top row: framed above only.
    assert_eq!(
        pieces_of(&mesh, IVec3::new(5, 6, 5), SOUTH),
        [Horizontal, Horizontal, Middle, Middle]
    );
    // A row: joined left and right; its end only on one side.
    let row = translucent(fixture(), &wall(4, 4, 3, 1, &[]));
    assert_eq!(pieces_of(&row, IVec3::new(5, 4, 5), SOUTH), [Horizontal; 4]);
    assert_eq!(
        pieces_of(&row, IVec3::new(6, 4, 5), SOUTH),
        [Horizontal, Outer, Horizontal, Outer]
    );
    // The top faces of the row join along it too, in their own plane.
    assert_eq!(
        pieces_of(&row, IVec3::new(5, 4, 5), IVec3::Y),
        [Horizontal; 4]
    );
}

/// A T where a column meets a row keeps the inner corners, and a hole in
/// a wall keeps the frame round it, corners included.
#[test]
fn t_junctions_and_holes_keep_their_corners() {
    // A row along y = 6, and a column down from its middle.
    let mut t = wall(4, 6, 3, 1, &[]);
    t.push((IVec3::new(5, 5, 5), block("glass")));
    let mesh = translucent(fixture(), &t);
    assert_eq!(
        pieces_of(&mesh, IVec3::new(5, 6, 5), SOUTH),
        [Horizontal, Horizontal, Inner, Inner]
    );
    // A 3×3 wall with its top left missing: the middle's top left
    // quarter turns an inner corner.
    let mesh = translucent(fixture(), &wall(4, 4, 3, 3, &[IVec3::new(4, 6, 5)]));
    assert_eq!(
        pieces_of(&mesh, IVec3::new(5, 5, 5), SOUTH),
        [Inner, Middle, Middle, Middle]
    );
}

/// A block standing out of the wall hides the face behind it, so the
/// wall's faces beside it keep their frame where they meet it; stone in
/// front of a neighbour does the same.
#[test]
fn a_block_in_front_keeps_the_frame() {
    for front in [block("glass"), block("stone")] {
        let mut blocks = wall(4, 4, 3, 1, &[]);
        blocks.push((IVec3::new(6, 4, 6), front));
        let mesh = translucent(fixture(), &blocks);
        assert_eq!(
            pieces_of(&mesh, IVec3::new(5, 4, 5), SOUTH),
            [Horizontal, Outer, Horizontal, Outer]
        );
    }
}

/// Stained glass joins only its own colour: the same tile.
#[test]
fn stained_glass_joins_only_its_own_colour() {
    let [red, blue] = ["red_glass", "blue_glass"]
        .map(|color| block_with("stained_glass", &[("color", &format!("fixture:{color}"))]));
    let mesh = translucent(
        fixture(),
        &[
            (IVec3::new(4, 4, 5), red),
            (IVec3::new(5, 4, 5), red),
            (IVec3::new(6, 4, 5), blue),
        ],
    );
    assert_eq!(
        pieces_of(&mesh, IVec3::new(5, 4, 5), SOUTH),
        [Horizontal, Outer, Horizontal, Outer]
    );
    assert_eq!(pieces_of(&mesh, IVec3::new(6, 4, 5), SOUTH), [Outer; 4]);
}

/// A wall running across a chunk border joins across it: the mesher
/// reads the next chunk's edge.
#[test]
fn walls_join_across_chunk_borders() {
    let mut middle = Chunk::default();
    let mut east = Chunk::default();
    middle.set(14, 4, 5, block("glass"));
    middle.set(15, 4, 5, block("glass"));
    east.set(0, 4, 5, block("glass"));
    let dark = ChunkLight::default();
    let n = Neighborhood::gather(|offset| match offset.to_array() {
        [0, 0, 0] => Some((&middle, &dark)),
        [1, 0, 0] => Some((&east, &dark)),
        _ => None,
    });
    let mesh = n.meshes(fixture()).translucent;
    assert_eq!(
        pieces_of(&mesh, IVec3::new(15, 4, 5), SOUTH),
        [Horizontal; 4]
    );
}

/// A connected texture on a turned block joins along its texture: turned
/// a quarter about Z, a row of panes along X joins above and below in
/// their texture, and turned panes join unturned ones.
#[test]
fn turned_blocks_join_along_their_texture() {
    let cube = std::fs::read_to_string(
        defaria_core::content::assets_dir().join("test-mods/fixture/models/cube.json5"),
    )
    .unwrap();
    let content = test_mod(&[
        ("models/cube.json5", &cube),
        (
            "textures/framed.json5",
            r#"{ layers: [{ image: "a", material: "grey" }], connect: { border: 1 } }"#,
        ),
        (
            "blocks/pane.json5",
            r#"{
                model: "cube",
                render: "translucent",
                properties: { turned: ["false", "true"] },
                textures: { all: "framed" },
                variants: [{ when: { turned: "true" }, rotate: [0, 0, 90] }],
            }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let pane = |turned: &str| {
        content
            .block_state("test:pane", &[("turned", turned)])
            .unwrap()
    };
    let row = |state: BlockState| {
        (4..7)
            .map(|x| (IVec3::new(x, 4, 5), state))
            .collect::<Vec<_>>()
    };
    let turned = translucent(&content, &row(pane("true")));
    assert_eq!(
        pieces_of(&turned, IVec3::new(5, 4, 5), SOUTH),
        [Vertical; 4]
    );
    let upright = translucent(&content, &row(pane("false")));
    assert_eq!(
        pieces_of(&upright, IVec3::new(5, 4, 5), SOUTH),
        [Horizontal; 4]
    );
    // A turned pane between two upright ones joins both.
    let mut mixed = row(pane("false"));
    mixed[1].1 = pane("true");
    let mesh = translucent(&content, &mixed);
    assert_eq!(pieces_of(&mesh, IVec3::new(5, 4, 5), SOUTH), [Vertical; 4]);
    assert_eq!(
        pieces_of(&mesh, IVec3::new(4, 4, 5), SOUTH),
        [Outer, Horizontal, Outer, Horizontal]
    );
}

/// Textures that don't connect carry no pieces, nor do fluids' faces.
#[test]
fn other_faces_carry_no_pieces() {
    let mesh = Neighborhood::from_fn(|pos| {
        let block = if pos.y == 4 && (4..7).contains(&pos.x) && pos.z == 5 {
            block("stone")
        } else {
            BlockState::AIR
        };
        (block, OPEN_SKY)
    })
    .mesh(fixture());
    assert_eq!(pieces_of(&mesh, IVec3::new(5, 4, 5), SOUTH), [Outer; 4]);
    // A row of water, which is translucent as glass is.
    let water = Neighborhood::with_fluid(|pos| {
        let (block, fluid) = if pos.y == 4 && (4..7).contains(&pos.x) && pos.z == 5 {
            defaria_core::world::split_fluid(fixture(), block("water"))
        } else {
            (BlockState::AIR, None)
        };
        (block, OPEN_SKY, fluid)
    })
    .meshes(fixture())
    .translucent;
    let Some(VertexAttributeValues::Uint32(pieces)) = water.attribute(ATTRIBUTE_PIECES) else {
        panic!("no pieces");
    };
    assert!(!pieces.is_empty());
    assert!(pieces.iter().all(|&p| p == 0), "{pieces:?}");
}

/// A test mod with a connected texture `framed`, joining blocks tagged
/// `joins` too, on a full block `pane`, a half-height block `low`, and a
/// full block `other` tagged `joins` whose texture doesn't connect.
fn joining() -> Content {
    let cube = std::fs::read_to_string(
        defaria_core::content::assets_dir().join("test-mods/fixture/models/cube.json5"),
    )
    .unwrap();
    let content = test_mod(&[
        ("models/cube.json5", &cube),
        (
            "models/low.json5",
            r#"{ boxes: [{ from: [0, 0, 0], to: [1, 0.5, 1] }] }"#,
        ),
        (
            "textures/framed.json5",
            r##"{ layers: [{ image: "a", material: "grey" }], connect: { border: 1, with: "#joins" } }"##,
        ),
        (
            "blocks/pane.json5",
            r#"{ model: "cube", render: "translucent", textures: { all: "framed" } }"#,
        ),
        (
            "blocks/low.json5",
            r#"{ model: "low", render: "translucent", textures: { all: "framed" } }"#,
        ),
        (
            "blocks/other.json5",
            r#"{ model: "cube", render: "translucent", tags: ["joins"], textures: { all: "a" } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    content
}

/// A texture's `with` joins the blocks it matches, though their faces
/// show something else; theirs, not connecting, don't join back.
#[test]
fn with_joins_the_blocks_it_matches() {
    let content = joining();
    let [pane, other] =
        ["pane", "other"].map(|b| content.default_state(&format!("test:{b}")).unwrap());
    let mesh = translucent(
        &content,
        &[(IVec3::new(5, 4, 5), pane), (IVec3::new(6, 4, 5), other)],
    );
    assert_eq!(
        pieces_of(&mesh, IVec3::new(5, 4, 5), SOUTH),
        [Outer, Horizontal, Outer, Horizontal]
    );
    assert_eq!(pieces_of(&mesh, IVec3::new(6, 4, 5), SOUTH), [Outer; 4]);
}

/// A neighbour whose face covers only part of the side, as a slab's
/// does, isn't joined: the frame stays along the edge it doesn't fill.
#[test]
fn partial_neighbours_dont_join() {
    let content = joining();
    let [pane, low] = ["pane", "low"].map(|b| content.default_state(&format!("test:{b}")).unwrap());
    let mesh = translucent(
        &content,
        &[(IVec3::new(5, 4, 5), pane), (IVec3::new(6, 4, 5), low)],
    );
    assert_eq!(pieces_of(&mesh, IVec3::new(5, 4, 5), SOUTH), [Outer; 4]);
    // Two alike line up, so they join.
    let mesh = translucent(
        &content,
        &[(IVec3::new(5, 4, 5), low), (IVec3::new(6, 4, 5), low)],
    );
    let Some(VertexAttributeValues::Uint32(pieces)) = mesh.attribute(ATTRIBUTE_PIECES) else {
        panic!("no pieces");
    };
    assert!(pieces.iter().any(|&p| p != 0), "the two don't join");
}
