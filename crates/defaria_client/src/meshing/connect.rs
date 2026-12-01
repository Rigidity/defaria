//! Connected textures in the mesh: which piece each quarter of a face
//! whose texture connects shows (see `defaria_core::content::Connect`),
//! from the neighbours around it in its plane. The vertex carries the
//! four choices ([`super::packed::PIECES`]), and the shader takes each
//! quarter from the same quarter of its piece.
//!
//! The neighbours are found along the face's texture: to the right of a
//! face is where its texture's `u` grows, below it where `v` does, in
//! the world, so rotated models and turned textures join the right way.

use bevy::prelude::*;

use defaria_core::content::{BakedFace, Piece};

/// The world directions a face's texture runs: right (`u` growing) and
/// down (`v` growing), each a step along an axis in the face's plane.
/// `None` for a face whose texture isn't laid square along two axes of
/// its plane (a plant's slanted quad), which doesn't connect.
pub fn texture_axes(face: &BakedFace) -> Option<(IVec3, IVec3)> {
    let [a, b, c] = [0, 1, 2].map(|i| face.vertices.get(i));
    let (a, b, c) = (a?, b?, c?);
    let (e1, e2) = (b.pos - a.pos, c.pos - a.pos);
    let (t1, t2) = (b.uv - a.uv, c.uv - a.uv);
    let det = t1.x * t2.y - t1.y * t2.x;
    if det.abs() < 1e-6 {
        return None;
    }
    // Each edge is right · its change in u + down · its change in v.
    let right = (e1 * t2.y - e2 * t1.y) / det;
    let down = (e2 * t1.x - e1 * t2.x) / det;
    let axis = |v: Vec3| {
        let unit = v.normalize_or_zero();
        let rounded = unit.round();
        (rounded.abs().element_sum() == 1.0 && unit.distance(rounded) < 1e-3)
            .then(|| rounded.as_ivec3())
    };
    let (right, down) = (axis(right)?, axis(down)?);
    let normal = face.normal.round().as_ivec3();
    (right.dot(normal) == 0 && down.dot(normal) == 0 && right.dot(down) == 0)
        .then_some((right, down))
}

/// The quarters of a face, as the shader numbers them: top left, top
/// right, bottom left and bottom right, each by which way it lies from
/// the middle (right, down).
const QUARTERS: [IVec2; 4] = [
    IVec2::new(-1, -1),
    IVec2::new(1, -1),
    IVec2::new(-1, 1),
    IVec2::new(1, 1),
];

/// Each quarter's piece, packed as [`super::packed::PIECES`] holds them,
/// from whether the face joins the neighbour at each offset (right,
/// down, each -1 to 1) along its texture.
pub fn pieces(joins: impl Fn(IVec2) -> bool) -> u16 {
    let mut around = [false; 9];
    for y in -1..=1 {
        for x in -1..=1 {
            around[(y * 3 + x + 4) as usize] = (x, y) != (0, 0) && joins(IVec2::new(x, y));
        }
    }
    let joined = |at: IVec2| around[(at.y * 3 + at.x + 4) as usize];
    QUARTERS
        .iter()
        .enumerate()
        .fold(0, |packed, (quarter, &toward)| {
            let piece = Piece::of(
                joined(toward.with_y(0)),
                joined(toward.with_x(0)),
                joined(toward),
            );
            packed | (piece as u16) << (3 * quarter)
        })
}

/// Which quarter of a face its texture coordinates `uv` are in, in
/// [`QUARTERS`] order. As the shader's `connected_frame`.
pub fn quarter_at(uv: Vec2) -> usize {
    (uv.x >= 0.5) as usize + 2 * (uv.y >= 0.5) as usize
}

/// The piece of each quarter in `packed`, in [`QUARTERS`] order.
pub fn unpack(packed: u16) -> [u8; 4] {
    std::array::from_fn(|quarter| (packed >> (3 * quarter) & 0b111) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Piece::*;
    use defaria_core::content::Vertex;

    /// The pieces of the face at the middle of `grid` (rows top down,
    /// `#` a neighbour it joins).
    fn pieces_in(grid: [&str; 3]) -> [Piece; 4] {
        let packed = pieces(|at| grid[(at.y + 1) as usize].as_bytes()[(at.x + 1) as usize] == b'#');
        unpack(packed).map(|piece| [Outer, Horizontal, Vertical, Inner, Middle][piece as usize])
    }

    /// Texture coordinates fall in the quarter of their corner.
    #[test]
    fn quarters_by_texture_coordinates() {
        for (quarter, &toward) in QUARTERS.iter().enumerate() {
            let uv = Vec2::splat(0.5) + toward.as_vec2() * 0.3;
            assert_eq!(quarter_at(uv), quarter, "{uv}");
        }
    }

    #[test]
    fn a_lone_face_shows_its_own_look() {
        assert_eq!(pieces_in(["...", ".#.", "..."]), [Outer; 4]);
        // Diagonals alone join nothing.
        assert_eq!(pieces_in(["#.#", ".#.", "#.#"]), [Outer; 4]);
    }

    #[test]
    fn a_straight_run_joins_along_it() {
        // In a row: joined left and right.
        assert_eq!(pieces_in(["...", "###", "..."]), [Horizontal; 4]);
        // The row's end: joined on one side only.
        assert_eq!(
            pieces_in(["...", "##.", "..."]),
            [Horizontal, Outer, Horizontal, Outer]
        );
        // In a column.
        assert_eq!(pieces_in([".#.", ".#.", ".#."]), [Vertical; 4]);
    }

    #[test]
    fn a_corner_of_a_wall_joins_inward() {
        // The top-left corner of a wall: joined right and down, and the
        // diagonal between them.
        assert_eq!(
            pieces_in(["...", ".##", ".##"]),
            [Outer, Horizontal, Vertical, Middle]
        );
    }

    #[test]
    fn a_t_junction_keeps_inner_corners() {
        // A row with a column going down from the middle.
        assert_eq!(
            pieces_in(["...", "###", ".#."]),
            [Horizontal, Horizontal, Inner, Inner]
        );
    }

    #[test]
    fn a_hole_in_a_wall_keeps_its_corner() {
        // Joined all round but for the voxel up and to the left.
        assert_eq!(
            pieces_in([".##", "###", "###"]),
            [Inner, Middle, Middle, Middle]
        );
        assert_eq!(pieces_in(["###", "###", "###"]), [Middle; 4]);
    }

    fn face(corners: [(Vec3, Vec2); 4], normal: Vec3) -> BakedFace {
        BakedFace {
            vertices: corners
                .iter()
                .map(|&(pos, uv)| Vertex { pos, uv })
                .collect(),
            normal,
            layer: 0,
            cull: None,
        }
    }

    /// A south face (+Z), its texture upright: right is +X, down is -Y.
    /// Turned a quarter, or mirrored, its axes turn with it.
    #[test]
    fn texture_axes_follow_the_texture() {
        let upright = face(
            [
                (Vec3::new(0.0, 0.0, 1.0), Vec2::new(0.0, 1.0)),
                (Vec3::new(1.0, 0.0, 1.0), Vec2::new(1.0, 1.0)),
                (Vec3::new(1.0, 1.0, 1.0), Vec2::new(1.0, 0.0)),
                (Vec3::new(0.0, 1.0, 1.0), Vec2::new(0.0, 0.0)),
            ],
            Vec3::Z,
        );
        assert_eq!(texture_axes(&upright), Some((IVec3::X, IVec3::NEG_Y)));
        // The texture turned a quarter clockwise on the face.
        let turned = face(
            [
                (Vec3::new(0.0, 0.0, 1.0), Vec2::new(1.0, 1.0)),
                (Vec3::new(1.0, 0.0, 1.0), Vec2::new(1.0, 0.0)),
                (Vec3::new(1.0, 1.0, 1.0), Vec2::new(0.0, 0.0)),
                (Vec3::new(0.0, 1.0, 1.0), Vec2::new(0.0, 1.0)),
            ],
            Vec3::Z,
        );
        assert_eq!(texture_axes(&turned), Some((IVec3::NEG_Y, IVec3::NEG_X)));
        // A slanted quad, as a plant's, doesn't connect.
        let slanted = face(
            [
                (Vec3::new(0.0, 0.0, 0.0), Vec2::new(0.0, 1.0)),
                (Vec3::new(1.0, 0.0, 1.0), Vec2::new(1.0, 1.0)),
                (Vec3::new(1.0, 1.0, 1.0), Vec2::new(1.0, 0.0)),
                (Vec3::new(0.0, 1.0, 0.0), Vec2::new(0.0, 0.0)),
            ],
            Vec3::new(1.0, 0.0, -1.0).normalize(),
        );
        assert_eq!(texture_axes(&slanted), None);
    }
}
