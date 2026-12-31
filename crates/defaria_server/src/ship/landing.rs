//! A landing is a local question about loaded voxels. Even the top of
//! the search box can be solid. A floor can be the roof of another cave.
use crate::{
    catch_up,
    save::region,
    simulation::Frozen,
    streaming::{ChunkLoader, WorldSource},
};
use bevy::{ecs::system::RunSystemOnce, prelude::*};
use defaria_core::{
    content::{BlockState, Content, Direction},
    physics::{Aabb, Body},
    streaming::Reach,
    world::{ChunkCoord, ChunkMap, Voxels},
};
use serde::{Deserialize, Serialize};

/// The bottom middle of the ship is aimed here. All offsets are from
/// the lowest corner of its bounding box.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Site {
    pub aim: IVec3,
    pub radius: i32,
    pub size: IVec3,
    pub(super) feet: Vec<IVec3>,
}

pub(super) fn region_at(pos: IVec3) -> IVec3 {
    region::split(ChunkCoord::split(pos).0.0).0
}

impl Site {
    pub fn new(aim: IVec3, radius: i32, blocks: &[IVec3]) -> (Self, IVec3) {
        let min = blocks.iter().copied().reduce(IVec3::min).unwrap();
        let max = blocks.iter().copied().reduce(IVec3::max).unwrap();
        let feet = blocks
            .iter()
            .filter(|p| p.y == min.y)
            .map(|p| *p - min)
            .collect();
        (
            Self {
                aim,
                radius,
                size: max - min + 1,
                feet,
            },
            min,
        )
    }

    fn target(&self) -> IVec3 {
        self.aim - (self.size / 2) * IVec3::new(1, 0, 1)
    }

    // Inclusive, with a layer below for support.
    fn bounds(&self) -> (IVec3, IVec3) {
        (
            self.target() - self.radius - IVec3::Y,
            self.target() + self.radius + self.size - 1,
        )
    }

    /// Keep exactly the chunk columns we need, independently of the
    /// player's view distance, terrain generator and sky lighting.
    pub fn load(&self, world: &mut World) -> Vec<Entity> {
        let (min, max) = self.bounds();
        let lo = ChunkCoord::split(min).0.0;
        let hi = ChunkCoord::split(max).0.0;
        let mut loaders = Vec::new();
        for x in lo.x..=hi.x {
            for z in lo.z..=hi.z {
                let origin = ChunkCoord(IVec3::new(x, lo.y, z)).origin();
                let reach = Reach {
                    above: hi.y - lo.y,
                    ..Reach::round(0)
                };
                loaders.push(
                    world
                        .spawn((
                            ChunkLoader::patch(reach),
                            Transform::from_translation(origin.as_vec3()),
                            GlobalTransform::from_translation(origin.as_vec3()),
                        ))
                        .id(),
                );
            }
        }
        loaders
    }

    pub fn loaded(&self, world: &World) -> bool {
        let map = world.resource::<ChunkMap>();
        let (min, max) = self.bounds();
        let lo = ChunkCoord::split(min).0.0;
        let hi = ChunkCoord::split(max).0.0;
        positions(hi - lo + 1).all(|p| {
            map.get(ChunkCoord(lo + p)).is_some_and(|chunk| {
                world.get::<Frozen>(chunk).is_none() && !catch_up::pending(world, chunk)
            })
        })
    }

    pub fn find(&self, world: &mut World) -> Option<IVec3> {
        let site = self.clone();
        // Only a handful of regions intersect even the largest search.
        // Check each once, before scanning individual cells.
        let (min, max) = self.bounds();
        let lo = region_at(min);
        let store = &world.resource::<WorldSource>().store;
        let read_only: Vec<_> = positions(region_at(max) - lo + 1)
            .map(|p| lo + p)
            .filter(|&region| store.read_only(region))
            .collect();
        world
            .run_system_once(
                move |voxels: Voxels, content: Res<Content>, bodies: Query<&Body>| {
                    let bodies: Vec<_> = bodies.iter().map(Body::aabb).collect();
                    site.search(
                        |p| {
                            if !read_only.is_empty() && read_only.contains(&region_at(p)) {
                                return Cell::Blocked;
                            }
                            let Some((state, None)) = voxels.get_with_fluid(p) else {
                                return Cell::Blocked;
                            };
                            if voxels.kept(p).is_some() {
                                return Cell::Blocked;
                            }
                            if state == BlockState::AIR || content.state(state).surface_detail {
                                return Cell::Empty;
                            }
                            let state = content.state(state);
                            if state.occludes(Direction::Up) && !state.collision.is_empty() {
                                Cell::Floor
                            } else {
                                Cell::Blocked
                            }
                        },
                        &bodies,
                    )
                },
            )
            .unwrap()
    }

    fn search(&self, mut read: impl FnMut(IVec3) -> Cell, bodies: &[Aabb]) -> Option<IVec3> {
        // Count occupied cells in any box in constant time. A large
        // almost-empty hangar shouldn't cost a hull scan per candidate.
        let (min, max) = self.bounds();
        let stride = max - min + 2;
        let index = |p: IVec3| ((p.z * stride.y + p.y) * stride.x + p.x) as usize;
        let mut sums = vec![0i32; stride.element_product() as usize];
        // The widest search is 32 + 2 * 24 blocks. One row fits in a
        // u128, so even a completely flat belly needs at most 32 probes.
        let mut feet = vec![0u128; self.size.z as usize];
        for foot in &self.feet {
            feet[foot.z as usize] |= 1u128 << foot.x;
        }
        let row = |p: IVec3| (p.z * stride.y + p.y) as usize;
        let mut floor = vec![0u128; (stride.y * stride.z) as usize];
        for p in positions(stride - 1) {
            let cell = read(min + p);
            let i = index(p + 1);
            if matches!(cell, Cell::Floor) {
                floor[row(p)] |= 1u128 << p.x;
            }
            sums[i] = i32::from(!matches!(cell, Cell::Empty));
            for axis in [IVec3::X, IVec3::Y, IVec3::Z] {
                sums[i] += sums[index(p + 1 - axis)];
                sums[i] -= sums[index(p + axis)];
            }
            sums[i] += sums[index(p)];
        }
        let count = |p: IVec3| {
            let at = |q| sums[index(q)];
            let high = p + self.size;
            let mut n = at(high) - at(p);
            for axis in [IVec3::X, IVec3::Y, IVec3::Z] {
                n += at(p + axis * self.size) - at(high - axis * self.size);
            }
            n
        };
        let mut best = None;
        let mut distance = i32::MAX;
        for offset in positions(IVec3::splat(2 * self.radius + 1)) {
            let delta = offset - self.radius;
            let d = delta.length_squared();
            if d >= distance {
                continue;
            }
            let p = self.target() + delta;
            let local = p - min;
            if count(local) != 0
                || !feet.iter().enumerate().any(|(z, mask)| {
                    let below = local - IVec3::Y + IVec3::Z * (z as i32);
                    floor[row(below)] & (mask << local.x) != 0
                })
            {
                continue;
            }
            let bounds = Aabb::new(p.as_dvec3(), (p + self.size).as_dvec3());
            if bodies.iter().any(|body| body.intersects(&bounds)) {
                continue;
            }
            best = Some(p);
            distance = d;
        }
        best
    }
}

#[derive(Clone, Copy)]
enum Cell {
    Empty,
    Floor,
    Blocked,
}

fn positions(size: IVec3) -> impl Iterator<Item = IVec3> {
    (0..size.z).flat_map(move |z| {
        (0..size.y).flat_map(move |y| (0..size.x).map(move |x| IVec3::new(x, y, z)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ships_can_land_over_a_dry_surface_detail_but_not_plants_or_water() {
        use defaria_core::content::{block, fixture};
        let mut app = crate::testing::world_app(fixture().clone()).build();
        let aim = crate::testing::HOME.as_ivec3();
        let (site, _) = Site::new(aim, 0, &[IVec3::ZERO]);
        let world = app.world_mut();
        for (state, allowed) in [("tuft", false), ("trace", true), ("water", false)] {
            world
                .run_system_once(move |mut voxels: Voxels| {
                    assert!(voxels.set(aim - IVec3::Y, block("stone")));
                    assert!(voxels.set(aim, block(state)));
                })
                .unwrap();
            assert_eq!(site.find(world), allowed.then_some(aim), "{state}");
        }
    }

    #[test]
    fn enclosed_decks_without_a_top_or_bottom() {
        for y in [-800000, 0, 800000] {
            let aim = IVec3::new(-16, y, -2);
            let (site, _) = Site::new(aim, 6, &[IVec3::ZERO, IVec3::splat(2)]);
            let deck = |p: IVec3| {
                if (p.y - y + 1).rem_euclid(5) == 0 {
                    Cell::Floor
                } else {
                    Cell::Empty
                }
            };
            let near = aim - IVec3::new(1, 0, 1);
            assert_eq!(site.search(deck, &[]), Some(near));
            // An occupied middle cell blocks even a hollow hull. Go to
            // the next deck, below the solid ceiling.
            assert_eq!(
                site.search(|p| if p.y == y + 1 { Cell::Blocked } else { deck(p) }, &[])
                    .unwrap()
                    .y
                    .abs_diff(y),
                5
            );
            let body = Aabb::new(aim.as_dvec3(), (aim + 1).as_dvec3());
            assert_ne!(site.search(deck, &[body]), Some(near));
        }
    }

    #[test]
    fn needs_a_clear_box_and_ground_under_a_real_foot() {
        let (site, _) = Site::new(IVec3::ZERO, 1, &[IVec3::ZERO, IVec3::splat(3)]);
        for cell in [Cell::Empty, Cell::Blocked, Cell::Floor] {
            assert_eq!(site.search(|_| cell, &[]), None);
        }
        assert_eq!(
            site.search(
                |p| if p == IVec3::NEG_Y {
                    Cell::Floor
                } else {
                    Cell::Empty
                },
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_full_width_footprint_checks_the_last_column() {
        let bottom = positions(IVec3::new(32, 1, 32)).collect::<Vec<_>>();
        let (site, _) = Site::new(IVec3::ZERO, 24, &bottom);
        assert_eq!(site.search(|_| Cell::Empty, &[]), None);
        let last = site.target() + IVec3::new(55, -1, 55);
        assert_eq!(
            site.search(|p| if p == last { Cell::Floor } else { Cell::Empty }, &[]),
            Some(site.target() + IVec3::new(24, 0, 24))
        );
    }
}
