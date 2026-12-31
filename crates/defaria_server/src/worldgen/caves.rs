//! Caves under `land`: carved out of the solid ground from 3D noise, down
//! to the planet's caves' `depth` under the surface.
//!
//! - **Tunnels** wind where two noises are both near 0: each is near 0 on
//!   a sheet through the ground, and two sheets cross in a line.
//! - **Caverns** open where a third noise is high, from `below` blocks
//!   under the surface, fading in over [`FADE`] blocks, so they're deeper
//!   down.
//!
//! Like the overhangs, the noise is sampled every few voxels at points
//! fixed in the world and blended ([`Lattice`]), so a voxel is carved or
//! not whichever chunk asks.
//!
//! Above the sea's level caves are dry. Below it, the generator floods
//! those under the sea (where they open to it) and leaves those under land
//! dry, and carves nothing below the sea's level in a column whose
//! neighbours are the other kind, so dry caves and the sea never meet:
//! no walls of water, and nothing for the flow to wake (see `Terrain`).

use bevy::prelude::*;

use super::{
    density::{Field, Lattice},
    shape::smoothstep,
};
use defaria_core::content::{Caverns, Caves};

/// The blocks caverns fade in over, from their `below`, and tunnels fade
/// out over, up to the caves' `depth`.
pub const FADE: f32 = 16.0;

/// Carves a planet's caves.
pub struct Carver {
    caves: Caves,
    /// The tunnels' two noises and their width.
    tunnels: Option<(Field, Field, f32)>,
    caverns: Option<(Field, Caverns)>,
}

/// The caves' noise over a box: see [`Carver::sample`].
pub struct CaveNoise {
    tunnels: Option<(Lattice, Lattice)>,
    caverns: Option<Lattice>,
}

impl Carver {
    pub fn new(seed: u64, caves: Caves) -> Self {
        Self {
            tunnels: caves.tunnels.map(|(noise, width)| {
                let a = Field::new(seed ^ 0x7A11_E101, noise);
                let b = Field::new(seed ^ 0x7A11_E202, noise);
                (a, b, width)
            }),
            caverns: caves
                .caverns
                .map(|caverns| (Field::new(seed ^ 0xCA7E_4115, caverns.noise), caverns)),
            caves,
        }
    }

    /// How far under the surface caves reach.
    pub fn depth(&self) -> i32 {
        self.caves.depth
    }

    /// The noise for the voxels from `min` to `max`, both included.
    pub fn sample(&self, min: IVec3, max: IVec3) -> CaveNoise {
        CaveNoise {
            tunnels: (self.tunnels.as_ref())
                .map(|(a, b, _)| (Lattice::new(a, min, max), Lattice::new(b, min, max))),
            caverns: (self.caverns.as_ref()).map(|(field, _)| Lattice::new(field, min, max)),
        }
    }

    /// Whether the voxel at `pos`, `depth` blocks under its column's
    /// surface (1 for the top voxel), is carved out, with `noise` over it.
    pub fn carved(&self, noise: &CaveNoise, pos: IVec3, depth: i32) -> bool {
        self.carved_by(
            depth,
            || {
                noise
                    .tunnels
                    .as_ref()
                    .map(|(a, b)| (a.at(pos), move || b.at(pos)))
            },
            || noise.caverns.as_ref().map(|lattice| lattice.at(pos)),
        )
    }

    /// [`Self::carved`], with the noise worked out at `pos` alone rather
    /// than blended from a lattice around it: for a far cell, where a
    /// lattice over its whole tile would cost far more than the few
    /// voxels asked.
    pub fn carved_at(&self, pos: IVec3, depth: i32) -> bool {
        self.carved_by(
            depth,
            || {
                self.tunnels
                    .as_ref()
                    .map(|(a, b, _)| (a.at(pos), move || b.at(pos)))
            },
            || self.caverns.as_ref().map(|(field, _)| field.at(pos)),
        )
    }

    /// Whether a voxel `depth` blocks under the surface is carved out,
    /// with the tunnels' two noises and the caverns' there.
    fn carved_by<B: FnOnce() -> f32>(
        &self,
        depth: i32,
        tunnels: impl FnOnce() -> Option<(f32, B)>,
        caverns: impl FnOnce() -> Option<f32>,
    ) -> bool {
        if depth < 1 || depth > self.caves.depth {
            return false;
        }
        let depth = depth as f32;
        let tunnel = || {
            let (Some((_, _, width)), Some((a, b))) = (&self.tunnels, tunnels()) else {
                return false;
            };
            // Narrowing to nothing over the last blocks of the caves' depth.
            let width = width
                * smoothstep(
                    self.caves.depth as f32,
                    self.caves.depth as f32 - FADE,
                    depth,
                );
            // The second square can only increase the distance. Skip its
            // noise sample if the first alone rules out a tunnel.
            let limit = width * width;
            let aa = a * a;
            if aa >= limit {
                return false;
            }
            let b = b();
            aa + b * b < limit
        };
        let cavern = || {
            let Some((_, caverns_def)) = &self.caverns else {
                return false;
            };
            let below = caverns_def.below as f32;
            let fade = smoothstep(below, below + FADE, depth);
            // At the edge the noise has to be at its very highest.
            fade > 0.0
                && caverns().is_some_and(|noise| {
                    noise > caverns_def.threshold + (1.0 - fade) * (1.0 - caverns_def.threshold)
                })
        };
        tunnel() || cavern()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use defaria_core::content::Noise3;

    fn caves() -> Caves {
        Caves {
            depth: 80,
            tunnels: Some((
                Noise3 {
                    scale: 64.0,
                    squash: 1.5,
                    octaves: 2,
                },
                0.12,
            )),
            caverns: Some(Caverns {
                noise: Noise3 {
                    scale: 64.0,
                    squash: 2.0,
                    octaves: 2,
                },
                threshold: 0.5,
                below: 40,
            }),
        }
    }

    #[test]
    fn tunnel_boundary_is_strict_and_does_not_skip_caverns() {
        let caves = caves();
        let width = caves.tunnels.unwrap().1;
        let carver = Carver::new(3, caves);
        let excluded = || Some((-width, || -> f32 { panic!("already outside the tunnel") }));
        assert!(!carver.carved_by(1, excluded, || None));
        assert!(carver.carved_by(60, excluded, || Some(1.0)));
        for a in [0.0, width.next_down(), width, width.next_up()] {
            for b in [0.0, width.next_down(), width, width.next_up()] {
                assert_eq!(
                    carver.carved_by(1, || Some((a, || b)), || None),
                    a * a + b * b < width * width
                );
            }
        }
    }

    /// Caves are carved only from just under the surface to their depth,
    /// tunnels at every depth in it and caverns only deep down; a share of
    /// the ground, not all of it nor none.
    #[test]
    fn caves_are_carved_within_their_depth() {
        let carver = Carver::new(3, caves());
        let (min, max) = (IVec3::new(0, -100, 0), IVec3::new(63, 0, 63));
        let noise = carver.sample(min, max);
        let mut by_depth = [0u32; 101];
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                for y in min.y..=max.y {
                    let depth = -y;
                    by_depth[depth as usize] +=
                        carver.carved(&noise, IVec3::new(x, y, z), depth) as u32;
                }
            }
        }
        assert_eq!(by_depth[0], 0, "nothing above the surface");
        assert!(
            by_depth[81..].iter().all(|&n| n == 0),
            "nothing below the depth"
        );
        let shallow: u32 = by_depth[1..30].iter().sum();
        let deep: u32 = by_depth[45..65].iter().sum();
        // Tunnels near the surface, more carved deeper where caverns are.
        assert!(shallow > 100, "{shallow} carved near the surface");
        assert!(deep > shallow * 20 / 29, "{deep} deep, {shallow} shallow");
        let all = 64 * 64 * 80;
        let carved: u32 = by_depth.iter().sum();
        assert!(carved < all / 5, "{carved} of {all} carved");
    }

    /// Without tunnels or caverns, nothing is carved.
    #[test]
    fn no_noise_no_caves() {
        let carver = Carver::new(
            3,
            Caves {
                tunnels: None,
                caverns: None,
                ..caves()
            },
        );
        let noise = carver.sample(IVec3::splat(-8), IVec3::splat(8));
        for y in -8..=0 {
            assert!(!carver.carved(&noise, IVec3::new(0, y, 0), -y));
        }
    }

    /// Worked out at a point alone, the caves are carved where the lattice
    /// carves them but for a few voxels on their edges.
    #[test]
    fn carved_at_a_point_is_carved_in_the_lattice() {
        let carver = Carver::new(3, caves());
        let (min, max) = (IVec3::new(0, -90, 0), IVec3::new(47, 0, 47));
        let noise = carver.sample(min, max);
        let (mut carved, mut differ) = (0, 0);
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let pos = IVec3::new(x, y, z);
                    let lattice = carver.carved(&noise, pos, -y + 1);
                    let point = carver.carved_at(pos, -y + 1);
                    carved += lattice as u32;
                    differ += (lattice != point) as u32;
                }
            }
        }
        assert!(carved > 1000, "{carved} carved");
        assert!(differ * 5 < carved, "{differ} of {carved} differ");
    }
}
