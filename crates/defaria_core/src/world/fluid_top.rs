//! The sloped surface of a fluid voxel ([`FluidTop`]): what's drawn, swum
//! in and fogged under.

use bevy::prelude::*;

/// What one of the voxels around a corner of a fluid's top is to that
/// corner's height (see [`FluidTop`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum AroundCorner {
    /// Not the same fluid: it doesn't count.
    Other,
    /// The same fluid, its surface this high (see
    /// [`fluid_surface`](super::fluid_surface)).
    Surface(f32),
    /// The same fluid, with the same fluid standing on it: a column, which
    /// raises the corner to a full block.
    Covered,
}

/// The surface of a fluid voxel: how high each corner of its top is, in
/// blocks above the voxel's bottom. Each corner is at the average height
/// of the voxels of the same fluid around it (the four that share its
/// vertical edge, this one among them), or a full block if any of them
/// has the same fluid standing on it. The one diagonally across counts only if
/// either voxel between it and this one holds the fluid too, so fluid
/// that merely touches at a corner doesn't pull on it. So a flat pool stays flat, a surface
/// slopes down toward where it flows, and two voxels of the same fluid
/// side by side meet at the same heights, with no step between them.
/// Each voxel's own height is sticky (see `sticky_step`), so the
/// corners are too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidTop {
    /// By corner: `[x][z]`, 0 at the voxel's low side and 1 at its high.
    corners: [[f32; 2]; 2],
}

impl FluidTop {
    /// The top of the fluid at `pos`, with `voxel` giving how high the same
    /// fluid is drawn in the voxel at a position, up the room its block
    /// leaves (see [`fluid_surface`](super::fluid_surface)), or `None` where
    /// there's none of it or nothing is loaded, which counts as neither the
    /// fluid nor anything over it. A voxel the fluid shares with a block (a
    /// slab in a pond) counts like any other. `falling` is whether the fluid
    /// there falls on into the voxel below: what lands in a voxel doesn't
    /// fill it to the top, and what falls past doesn't raise what's beside
    /// it. Meshing and swimming both build it here (through
    /// [`Falls::top`](super::fluid_fall::Falls::top)), so they see the same
    /// surface.
    pub fn of(
        pos: IVec3,
        voxel: impl Fn(IVec3) -> Option<f32>,
        falling: impl Fn(IVec3) -> bool,
    ) -> Self {
        Self::around(|offset| {
            let at = pos + IVec3::new(offset.x, 0, offset.y);
            let Some(height) = voxel(at) else {
                return AroundCorner::Other;
            };
            let above = at + IVec3::Y;
            if voxel(above).is_none() {
                AroundCorner::Surface(height)
            } else if !falling(above) {
                AroundCorner::Covered
            } else if falling(at) {
                AroundCorner::Other
            } else {
                AroundCorner::Surface(height)
            }
        })
    }

    /// The top of a fluid voxel, from what each voxel beside it (and
    /// diagonally) is to its corners, by offset in X and Z from it
    /// (each -1, 0 or 1; `(0, 0)` is the voxel itself).
    fn around(voxel: impl Fn(IVec2) -> AroundCorner) -> Self {
        let around: [[AroundCorner; 3]; 3] = std::array::from_fn(|x| {
            std::array::from_fn(|z| voxel(IVec2::new(x as i32 - 1, z as i32 - 1)))
        });
        let corner = |x: usize, z: usize| {
            // The voxel diagonally across the corner, and whether it's
            // joined to this one through either voxel beside both: one
            // that only touches at the corner doesn't count, or a pool
            // would lean toward water it isn't connected to.
            let diagonal = (2 * x, 2 * z);
            let joined = around[diagonal.0][1] != AroundCorner::Other
                || around[1][diagonal.1] != AroundCorner::Other;
            let (mut sum, mut count) = (0.0, 0);
            for column in [x, x + 1] {
                for row in [z, z + 1] {
                    if (column, row) == diagonal && !joined {
                        continue;
                    }
                    match around[column][row] {
                        AroundCorner::Covered => return 1.0,
                        AroundCorner::Surface(height) => {
                            sum += height;
                            count += 1;
                        }
                        AroundCorner::Other => {}
                    }
                }
            }
            if count == 0 { 0.0 } else { sum / count as f32 }
        };
        Self {
            corners: std::array::from_fn(|x| std::array::from_fn(|z| corner(x, z))),
        }
    }

    /// A top at `height` all over.
    #[cfg(any(test, feature = "test-support"))]
    pub fn flat(height: f32) -> Self {
        Self {
            corners: [[height; 2]; 2],
        }
    }

    /// The height of the corner at `x` and `z`, each 0 or 1.
    pub fn corner(&self, x: usize, z: usize) -> f32 {
        self.corners[x][z]
    }

    /// The height of the surface at `xz` in the voxel (each from 0 to 1),
    /// blended between the corners. The drawn top is two triangles, which
    /// can differ from this by no more than its slope across the voxel.
    pub fn at(&self, xz: Vec2) -> f32 {
        let [[a, b], [c, d]] = self.corners;
        let xz = xz.clamp(Vec2::ZERO, Vec2::ONE);
        let low = a + (c - a) * xz.x;
        let high = b + (d - b) * xz.x;
        low + (high - low) * xz.y
    }

    /// Whether every corner is a full block high.
    pub fn is_full(&self) -> bool {
        self.corners.iter().flatten().all(|&h| h >= 1.0)
    }

    /// The height at a vertex of the voxel's model, by its X and Z.
    pub fn at_vertex(&self, pos: Vec3) -> f32 {
        self.corner((pos.x > 0.5) as usize, (pos.z > 0.5) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The top of the fluid at the middle of a 3×3 patch, each voxel given
    /// as what it is to the corners.
    fn top_of(patch: [[AroundCorner; 3]; 3]) -> FluidTop {
        FluidTop::around(|offset| patch[(offset.x + 1) as usize][(offset.y + 1) as usize])
    }

    /// Each corner is at the average height of the same fluid around it,
    /// leaving out anything else; a column beside a corner raises it to a
    /// full block.
    #[test]
    fn corners_average_the_fluid_around_them() {
        use AroundCorner::{Covered, Other, Surface};
        let half = Surface(0.5);
        // A flat pool stays flat, and so does its edge.
        assert_eq!(top_of([[half; 3]; 3]), FluidTop::flat(0.5));
        assert_eq!(
            top_of([[Other; 3], [half; 3], [half; 3]]),
            FluidTop::flat(0.5)
        );
        // A step down from a full row slopes from it.
        let top = top_of([[Surface(1.0); 3], [half; 3], [Surface(0.25); 3]]);
        assert_eq!(top.corner(0, 0), 0.75);
        assert_eq!(top.corner(0, 1), 0.75);
        assert_eq!(top.corner(1, 0), 0.375);
        assert_eq!(top.at(Vec2::new(0.5, 0.5)), 0.5625);
        // A column on one diagonal raises only that corner.
        let mut patch = [[half; 3]; 3];
        patch[2][2] = Covered;
        let top = top_of(patch);
        assert_eq!(top.corner(1, 1), 1.0);
        assert_eq!(
            [top.corner(0, 0), top.corner(0, 1), top.corner(1, 0)],
            [0.5; 3]
        );
        // Fluid touching only at a corner, with walls on both sides
        // between, doesn't pull that corner: not a fuller voxel, not a
        // column.
        for diagonal in [Surface(1.0), Covered] {
            let mut patch = [[Other; 3]; 3];
            patch[1][1] = half;
            patch[2][2] = diagonal;
            assert_eq!(top_of(patch), FluidTop::flat(0.5));
        }
        // Joined through either side, it counts again.
        let mut patch = [[Other; 3]; 3];
        patch[1][1] = half;
        patch[2][1] = half;
        patch[2][2] = Surface(1.0);
        assert_eq!(top_of(patch).corner(1, 1), 2.0 / 3.0);
        // A voxel that's a column itself is full all round.
        let mut patch = [[Other; 3]; 3];
        patch[1][1] = Covered;
        assert!(top_of(patch).is_full());
    }
}
