//! Skipping chunks hidden behind terrain (#325), Minecraft's "advanced
//! culling": a chunk the camera can't see into through open voxels isn't
//! drawn, underground and in valleys most of them.
//!
//! Each chunk knows which of its six faces see each other through it
//! ([`ChunkOpenings`]): open voxels (any but opaque blocks and fluids)
//! joined from one face to the other. It's worked out from the chunk's
//! own blocks when they change, by a flood fill over the chunk.
//!
//! Each time the camera moves into another chunk, or chunks load,
//! unload or open and close, [`cull_hidden_chunks`] walks the loaded
//! chunks from the camera's, a step at a time through their faces: into
//! a chunk through one face, on out of it through each face that face
//! sees, and never back the way it's come (a step against any direction
//! taken on the way is dropped, which keeps the walk from going round
//! behind walls). A chunk the walk doesn't reach is hidden
//! ([`Visibility::Hidden`]), its see-through parts with it.
//!
//! That's conservative where it matters: a chunk is only hidden when no
//! path of open voxels runs from the camera's chunk to it heading away
//! from the camera, so terrain that could be seen is drawn; what it lets
//! through that's hidden anyway (a cave behind a hill, seen through
//! chunks that are open at both sides) is left to the frustum and the
//! depth test. Chunks whose openings aren't known yet count as open
//! throughout.
//!
//! Bevy's own occlusion culling (on the GPU, against a depth prepass)
//! wasn't used: the chunk material has no prepass, since Bevy's prepass
//! shader can't read its packed vertices, and it would only save the
//! GPU's work, not the CPU's per chunk (see `docs/decisions.md`).

use std::collections::VecDeque;

use bevy::{platform::collections::HashSet, prelude::*};

use crate::fly_camera::FlyCamera;
use defaria_core::{
    content::Content,
    world::{CHUNK_SIZE, CHUNK_VOLUME, Chunk, ChunkCoord, ChunkMap},
};

pub struct ChunkCullingPlugin;

impl Plugin for ChunkCullingPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ChunkOpenings>()
            .register_type::<CullingStats>()
            .init_resource::<CullingStats>()
            .add_systems(
                PostUpdate,
                (find_openings, cull_hidden_chunks)
                    .chain()
                    .before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
            );
    }
}

/// The six faces of a chunk, in the order [`ChunkOpenings`] numbers them:
/// -X, +X, -Y, +Y, -Z, +Z.
pub const FACES: [IVec3; 6] = [
    IVec3::NEG_X,
    IVec3::X,
    IVec3::NEG_Y,
    IVec3::Y,
    IVec3::NEG_Z,
    IVec3::Z,
];

/// The face opposite face `face`.
const fn opposite(face: usize) -> usize {
    face ^ 1
}

/// Which of a chunk's faces see each other through its open voxels: a
/// bit for each pair of faces (see [`ChunkOpenings::connects`]).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct ChunkOpenings(u16);

impl ChunkOpenings {
    /// Every face sees every other: a chunk of air.
    pub const OPEN: Self = Self((1 << 15) - 1);
    /// No face sees another: solid rock.
    pub const CLOSED: Self = Self(0);

    /// The bit for faces `a` and `b`, which differ.
    fn bit(a: usize, b: usize) -> u16 {
        let (low, high) = (a.min(b), a.max(b));
        // Pairs in order: (0,1)..(0,5), (1,2)..(1,5), ...
        let index = low * 5 - low * (low.saturating_sub(1)) / 2 + (high - low - 1);
        1 << index
    }

    /// Whether faces `a` and `b` see each other through the chunk. A face
    /// always sees itself.
    pub fn connects(self, a: usize, b: usize) -> bool {
        a == b || self.0 & Self::bit(a, b) != 0
    }

    /// The openings of `chunk`, where `open` says which blocks let the
    /// eye through.
    pub fn of(chunk: &Chunk, open: impl Fn(defaria_core::content::BlockState) -> bool) -> Self {
        if let Some(state) = chunk.voxels().uniform() {
            return if open(state) {
                Self::OPEN
            } else {
                Self::CLOSED
            };
        }
        let size = CHUNK_SIZE as i32;
        let mut seen = vec![false; CHUNK_VOLUME];
        let mut openings = 0u16;
        let mut queue = Vec::new();
        for start in 0..CHUNK_VOLUME {
            if seen[start] || !open(chunk.voxels().get(start)) {
                continue;
            }
            // One body of open voxels: the faces it reaches see each other.
            seen[start] = true;
            queue.push(start);
            let mut faces = 0u8;
            while let Some(index) = queue.pop() {
                let pos = Chunk::position_of(index);
                for (face, step) in FACES.iter().enumerate() {
                    let next = pos + *step;
                    if next.cmplt(IVec3::ZERO).any() || next.cmpge(IVec3::splat(size)).any() {
                        faces |= 1 << face;
                        continue;
                    }
                    let next = Chunk::index_of(next);
                    if !seen[next] && open(chunk.voxels().get(next)) {
                        seen[next] = true;
                        queue.push(next);
                    }
                }
            }
            for a in 0..6 {
                for b in a + 1..6 {
                    if faces & (1 << a) != 0 && faces & (1 << b) != 0 {
                        openings |= Self::bit(a, b);
                    }
                }
            }
            if openings == Self::OPEN.0 {
                break;
            }
        }
        Self(openings)
    }
}

/// How the last culling went, for the headless `memory` report.
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Resource)]
pub struct CullingStats {
    /// Chunks the walk reached, drawn if they're in view.
    pub reached: usize,
    /// Loaded chunks hidden behind terrain.
    pub hidden: usize,
}

/// Works out the openings of the chunks whose blocks changed.
fn find_openings(
    mut commands: Commands,
    chunks: Query<(Entity, &Chunk, Option<&ChunkOpenings>), Changed<Chunk>>,
    content: Res<Content>,
) {
    let open = |state| !content.state(state).is_opaque();
    for (entity, chunk, before) in &chunks {
        let openings = ChunkOpenings::of(chunk, open);
        if before != Some(&openings) {
            commands.entity(entity).insert(openings);
        }
    }
}

/// Hides the chunks the camera can't see into through open voxels, and
/// shows the rest (see the module docs), when the camera has moved into
/// another chunk or chunks have changed.
fn cull_hidden_chunks(
    camera: Option<Single<&GlobalTransform, With<FlyCamera>>>,
    map: Res<ChunkMap>,
    changed: Query<(), Or<(Changed<ChunkOpenings>, Added<Chunk>)>>,
    mut removed: RemovedComponents<Chunk>,
    openings: Query<&ChunkOpenings>,
    mut chunks: Query<(&ChunkCoord, &mut Visibility), With<Chunk>>,
    mut last: Local<Option<IVec3>>,
    mut stats: ResMut<CullingStats>,
) {
    let Some(camera) = camera else {
        return;
    };
    let eye = ChunkCoord::split(camera.translation().floor().as_ivec3())
        .0
        .0;
    let removed = removed.read().count() > 0;
    if *last == Some(eye) && changed.is_empty() && !removed {
        return;
    }
    *last = Some(eye);
    let reached = reach(eye, |coord| {
        let entity = map.get(ChunkCoord(coord))?;
        Some(openings.get(entity).copied().unwrap_or(ChunkOpenings::OPEN))
    });
    let mut hidden = 0;
    for (coord, mut visibility) in &mut chunks {
        let shown = if reached.contains(&coord.0) {
            Visibility::Inherited
        } else {
            hidden += 1;
            Visibility::Hidden
        };
        visibility.set_if_neq(shown);
    }
    *stats = CullingStats {
        reached: reached.len(),
        hidden,
    };
}

/// The chunks a walk from the chunk at `eye` reaches through open faces
/// (see the module docs). `openings` gives a loaded chunk's openings, and
/// `None` for a chunk that isn't loaded, which the walk doesn't enter.
/// The eye's own chunk is reached and open throughout, whatever it holds,
/// so the camera in a wall still sees out.
pub fn reach(eye: IVec3, openings: impl Fn(IVec3) -> Option<ChunkOpenings>) -> HashSet<IVec3> {
    let mut reached = HashSet::new();
    reached.insert(eye);
    // Each chunk with the face it was entered by (none for the eye's) and
    // the directions taken to get there.
    let mut queue = VecDeque::from([(eye, None::<usize>, 0u8)]);
    while let Some((coord, entered, taken)) = queue.pop_front() {
        let open = match entered {
            None => ChunkOpenings::OPEN,
            Some(_) => openings(coord).unwrap_or(ChunkOpenings::CLOSED),
        };
        for (face, step) in FACES.iter().enumerate() {
            // Never back against a direction already taken.
            if taken & (1 << opposite(face)) != 0 {
                continue;
            }
            if let Some(entered) = entered
                && !open.connects(entered, face)
            {
                continue;
            }
            let next = coord + *step;
            if reached.contains(&next) || openings(next).is_none() {
                continue;
            }
            reached.insert(next);
            queue.push_back((next, Some(opposite(face)), taken | 1 << face));
        }
    }
    reached
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::{BlockState, block, fixture};

    fn open(state: BlockState) -> bool {
        !fixture().state(state).is_opaque()
    }

    #[test]
    fn every_pair_of_faces_has_its_own_bit() {
        let mut bits = HashSet::new();
        for a in 0..6 {
            for b in a + 1..6 {
                let bit = ChunkOpenings::bit(a, b);
                assert_eq!(bit, ChunkOpenings::bit(b, a));
                assert!(bits.insert(bit), "{a}, {b}");
                assert!(ChunkOpenings::OPEN.connects(a, b));
                assert!(!ChunkOpenings::CLOSED.connects(a, b));
            }
        }
        assert_eq!(bits.len(), 15);
    }

    /// Air sees through everywhere, rock nowhere; a tunnel along X joins
    /// only its two ends, and a pit open at the top joins the top to
    /// nothing but itself.
    #[test]
    fn openings_follow_the_open_voxels() {
        let air = Chunk::filled(BlockState::AIR);
        let rock = Chunk::filled(block("stone"));
        assert_eq!(ChunkOpenings::of(&air, open), ChunkOpenings::OPEN);
        assert_eq!(ChunkOpenings::of(&rock, open), ChunkOpenings::CLOSED);

        let mut tunnel = rock.clone();
        for x in 0..16 {
            tunnel.set(x, 5, 5, BlockState::AIR);
        }
        let openings = ChunkOpenings::of(&tunnel, open);
        assert!(openings.connects(0, 1));
        for (a, b) in [(0, 2), (1, 3), (2, 3), (4, 5), (0, 4)] {
            assert!(!openings.connects(a, b), "{a} {b}");
        }

        let mut pit = rock.clone();
        for y in 8..16 {
            pit.set(5, y, 5, BlockState::AIR);
        }
        assert_eq!(ChunkOpenings::of(&pit, open), ChunkOpenings::CLOSED);

        // Glass and leaves let the eye through, as air does.
        let mut window = rock;
        for x in 0..16 {
            window.set(x, 5, 5, block("leaves"));
        }
        assert!(ChunkOpenings::of(&window, open).connects(0, 1));
    }

    /// A world of chunks, each open or closed, loaded in a box.
    fn world(
        size: IVec3,
        closed: impl Fn(IVec3) -> bool,
    ) -> impl Fn(IVec3) -> Option<ChunkOpenings> {
        move |coord: IVec3| {
            if coord.cmplt(IVec3::ZERO).any() || coord.cmpge(size).any() {
                return None;
            }
            Some(if closed(coord) {
                ChunkOpenings::CLOSED
            } else {
                ChunkOpenings::OPEN
            })
        }
    }

    /// In open air every loaded chunk is reached; behind a wall of solid
    /// chunks, nothing is but the wall itself; the eye's chunk is always
    /// reached, open or not.
    #[test]
    fn the_walk_stops_at_solid_chunks() {
        let size = IVec3::new(8, 3, 8);
        let all = reach(IVec3::new(1, 1, 1), world(size, |_| false));
        assert_eq!(all.len(), 8 * 3 * 8);
        // A wall of rock at x = 4, the whole height and depth.
        let walled = reach(IVec3::new(1, 1, 1), world(size, |c| c.x == 4));
        assert!(
            walled.contains(&IVec3::new(4, 1, 1)),
            "the wall's face is drawn"
        );
        assert!(!walled.iter().any(|c| c.x > 4), "nothing behind it");
        assert_eq!(walled.len(), 5 * 3 * 8);
        // In the rock itself: its chunk, the chunks around it (whose faces
        // it might see, from a hollow in it) and on through the open ones.
        let buried = reach(IVec3::new(4, 1, 1), world(size, |c| c.x == 4));
        assert!(buried.contains(&IVec3::new(4, 1, 1)));
        assert!(buried.contains(&IVec3::new(3, 1, 1)) && buried.contains(&IVec3::new(7, 1, 1)));
        assert!(buried.contains(&IVec3::new(4, 1, 2)), "rock beside it");
        assert!(!buried.contains(&IVec3::new(4, 1, 3)), "rock beyond that");
    }

    /// A hole in the wall lets the walk through, on into everything open
    /// beyond it heading away; but it never turns back toward the eye
    /// round the far side of the wall.
    #[test]
    fn the_walk_goes_through_holes_but_never_back() {
        let size = IVec3::new(9, 1, 9);
        let hole = IVec3::new(4, 0, 4);
        let wall = move |c: IVec3| c.x == 4 && c != hole;
        let reached = reach(IVec3::new(1, 0, 4), world(size, wall));
        // Beyond the hole, ahead and to both sides.
        for c in [
            IVec3::new(5, 0, 4),
            IVec3::new(8, 0, 4),
            IVec3::new(8, 0, 0),
            IVec3::new(8, 0, 8),
        ] {
            assert!(reached.contains(&c), "{c}");
        }
        // Not back through the hole the other way: the eye's side is all
        // reached directly anyway.
        assert!(reached.contains(&IVec3::new(0, 0, 0)));
    }

    /// Through the systems: a camera in open air with a solid wall of
    /// chunks east of it sees the wall but nothing behind it, and once
    /// a hole opens through the wall, the chunks behind it show again.
    #[test]
    fn chunks_behind_a_wall_are_hidden_until_it_opens() {
        use defaria_core::testing::{ChunkMapPlugin, insert_chunk};
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ChunkMapPlugin, ChunkCullingPlugin))
            .insert_resource(fixture().clone());
        app.world_mut().spawn((
            FlyCamera::default(),
            GlobalTransform::from_translation(Vec3::new(8.0, 8.0, 8.0)),
        ));
        let mut entities = bevy::platform::collections::HashMap::new();
        for x in 0..5 {
            for z in -1..=1 {
                let coord = IVec3::new(x, 0, z);
                let block = if x == 2 {
                    block("stone")
                } else {
                    BlockState::AIR
                };
                let entity = insert_chunk(
                    &mut app,
                    coord,
                    (Chunk::filled(block), Visibility::default()),
                );
                entities.insert(coord, entity);
            }
        }
        app.update();
        let shown = |app: &App, coord: IVec3| {
            *app.world().get::<Visibility>(entities[&coord]).unwrap() != Visibility::Hidden
        };
        assert!(shown(&app, IVec3::new(1, 0, 0)));
        assert!(shown(&app, IVec3::new(2, 0, 0)), "the wall");
        assert!(!shown(&app, IVec3::new(3, 0, 0)), "behind the wall");
        assert!(!shown(&app, IVec3::new(4, 0, 1)), "behind the wall");
        assert_eq!(app.world().resource::<CullingStats>().hidden, 6);

        // A tunnel through the wall's middle chunk.
        let mut wall = app
            .world_mut()
            .get_mut::<Chunk>(entities[&IVec3::new(2, 0, 0)])
            .unwrap();
        for x in 0..16 {
            wall.set(x, 8, 8, BlockState::AIR);
        }
        app.update();
        assert!(shown(&app, IVec3::new(3, 0, 0)));
        assert!(shown(&app, IVec3::new(4, 0, 1)), "on and to the side");
        assert_eq!(app.world().resource::<CullingStats>().hidden, 0);
    }
}
