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
//! behind walls). A chunk entered again through another face is walked on
//! from that one too: every way in counts, not just the first. The walk
//! runs over a grid of the box the loaded chunks are in, indexed
//! directly, through the chunks in it that aren't loaded as if open: the
//! sky between the camera and the land around it isn't loaded (see
//! `StreamingSettings::surface`). Chunks that
//! load or unload are walked again at most [`LOADS_WAIT_FRAMES`] later
//! (one that loads is shown meanwhile), since streaming loads chunks
//! most frames. A chunk the walk doesn't reach is hidden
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
//! While the local player flies through blocks ([`Player::noclip`]) the
//! camera may be inside rock, where no opening leads anywhere, so every
//! chunk is drawn then.
//!
//! Bevy's own occlusion culling (on the GPU, against a depth prepass)
//! wasn't used: the chunk material has no prepass, since Bevy's prepass
//! shader can't read its packed vertices, and it would only save the
//! GPU's work, not the CPU's per chunk (see `docs/decisions.md`).

use std::collections::VecDeque;

use bevy::prelude::*;

use crate::fly_camera::EyeView;
use defaria_core::{
    content::Content,
    player::{LocalPlayer, Player},
    world::{CHUNK_SIZE, CHUNK_VOLUME, Chunk, ChunkCoord, ChunkMap, ChunkReader},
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
                    // From where the camera is this frame.
                    .after(bevy::transform::TransformSystems::Propagate)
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

/// How many frames chunks loading or unloading wait to be walked again,
/// at most: a chunk that loads is shown until then, and streaming loads
/// chunks most frames, where walking every frame would cost a couple of
/// milliseconds each.
const LOADS_WAIT_FRAMES: u32 = 10;

/// Hides the chunks the camera can't see into through open voxels, and
/// shows the rest (see the module docs): at once when the camera has
/// moved into another chunk or chunks have opened or closed, and
/// [`LOADS_WAIT_FRAMES`] after chunks load or unload.
fn cull_hidden_chunks(
    origin: crate::origin::Origin,
    camera: Option<Single<&GlobalTransform, With<EyeView>>>,
    players: Query<&Player, With<LocalPlayer>>,
    map: Res<ChunkMap>,
    blocks: Query<&'static Chunk>,
    content: Res<Content>,
    opened: Query<Ref<ChunkOpenings>, Changed<ChunkOpenings>>,
    added: Query<(), Added<Chunk>>,
    mut removed: RemovedComponents<Chunk>,
    mut chunks: Query<(&ChunkCoord, Option<&ChunkOpenings>, &mut Visibility), With<Chunk>>,
    mut last: Local<Option<(IVec3, bool)>>,
    mut loads_waiting: Local<Option<u32>>,
    mut stats: ResMut<CullingStats>,
) {
    let Some(camera) = camera else {
        return;
    };
    // The rendered eye can cross a face before the body (view bob,
    // interpolation, or switching noclip off inside a block). No walk
    // from an opaque or missing voxel can prove anything is hidden.
    let voxel = origin.voxel(camera.translation());
    let eye = ChunkCoord::split(voxel).0.0;
    let through_walls = players.iter().any(|player| player.noclip)
        || ChunkReader::new(&map, &blocks)
            .get(voxel)
            .is_none_or(|state| content.state(state).is_opaque());
    if !added.is_empty() || removed.read().count() > 0 {
        loads_waiting.get_or_insert(0);
    }
    let loads_due = loads_waiting.is_some_and(|frames| frames >= LOADS_WAIT_FRAMES);
    // Openings found for a chunk that's just loaded wait with its load.
    let opened = opened.iter().any(|openings| !openings.is_added());
    if *last == Some((eye, through_walls)) && !opened && !loads_due {
        if let Some(frames) = &mut *loads_waiting {
            *frames += 1;
        }
        return;
    }
    *last = Some((eye, through_walls));
    *loads_waiting = None;
    let grid = (!through_walls).then(|| {
        Grid::of(chunks.iter().map(|(coord, openings, _)| {
            (coord.0, openings.copied().unwrap_or(ChunkOpenings::OPEN))
        }))
    });
    let reached = grid.as_ref().map(|grid| grid.reach(eye));
    let mut hidden = 0;
    let mut count = 0;
    for (coord, _, mut visibility) in &mut chunks {
        let shown = if reached.as_ref().is_none_or(|reached| reached.get(coord.0)) {
            count += 1;
            Visibility::Inherited
        } else {
            hidden += 1;
            Visibility::Hidden
        };
        visibility.set_if_neq(shown);
    }
    *stats = CullingStats {
        reached: count,
        hidden,
    };
}

/// The loaded chunks' openings in a box around them, indexed directly by
/// `x`, layer and `z`. Each height with a chunk loaded is a layer, and each
/// run of heights between with none is one layer too, all open: the land
/// is loaded under a player however high it flies, and the sky between
/// shouldn't make the grid as tall.
pub struct Grid {
    /// The lowest `x` and `z`; `y` unused.
    min: IVec3,
    /// Columns along `x`, layers, and columns along `z`.
    size: IVec3,
    /// The lowest height of each layer, from the bottom up.
    layers: Vec<i32>,
    /// The highest height.
    top: i32,
    /// Each chunk's openings, or `None` where none is loaded.
    cells: Vec<Option<ChunkOpenings>>,
}

/// Which chunks of a [`Grid`] a walk reached.
pub struct Reached<'a> {
    grid: &'a Grid,
    /// The faces each chunk was entered by (bit 6 for the eye's).
    entered: Vec<u8>,
}

impl Reached<'_> {
    /// Whether the walk reached the chunk at `coord`.
    pub fn get(&self, coord: IVec3) -> bool {
        self.grid.index(coord).is_some_and(|i| self.entered[i] != 0)
    }

    /// How many chunks it reached.
    pub fn len(&self) -> usize {
        self.entered.iter().filter(|&&e| e != 0).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Grid {
    /// The grid of `chunks`, each a coordinate and its openings.
    pub fn of(chunks: impl Iterator<Item = (IVec3, ChunkOpenings)> + Clone) -> Self {
        let (mut min, mut max) = (IVec3::MAX, IVec3::MIN);
        let mut heights = std::collections::BTreeSet::new();
        for (coord, _) in chunks.clone() {
            (min, max) = (min.min(coord), max.max(coord));
            heights.insert(coord.y);
        }
        if min.x > max.x {
            return Self {
                min: IVec3::ZERO,
                size: IVec3::ZERO,
                layers: Vec::new(),
                top: 0,
                cells: Vec::new(),
            };
        }
        // A layer at each height with chunks, and one starting just over
        // each where the next isn't loaded.
        let mut layers = Vec::new();
        for &y in &heights {
            if layers.last() != Some(&y) {
                layers.push(y);
            }
            if y < max.y && !heights.contains(&(y + 1)) {
                layers.push(y + 1);
            }
        }
        let size = IVec3::new(max.x - min.x + 1, layers.len() as i32, max.z - min.z + 1);
        let mut grid = Self {
            min,
            size,
            layers,
            top: max.y,
            cells: vec![None; size.element_product() as usize],
        };
        for (coord, openings) in chunks {
            let i = grid.index(coord).expect("inside the box");
            grid.cells[i] = Some(openings);
        }
        grid
    }

    /// The layer holding height `y`, if it's in the grid.
    fn layer(&self, y: i32) -> Option<i32> {
        let first = *self.layers.first()?;
        if y < first || y > self.top {
            return None;
        }
        // The usual streamed cylinder has no gaps.
        if self.layers.len() - 1 == self.top.abs_diff(first) as usize {
            return Some(y - first);
        }
        Some(self.layers.partition_point(|&low| low <= y) as i32 - 1)
    }

    /// The index of the chunk at `coord`, by its layer.
    fn index(&self, coord: IVec3) -> Option<usize> {
        self.index_at(IVec3::new(coord.x, self.layer(coord.y)?, coord.z))
    }

    /// The index of the cell at `x`, layer and `z`.
    fn index_at(&self, at: IVec3) -> Option<usize> {
        let at = at - IVec3::new(self.min.x, 0, self.min.z);
        if at.cmplt(IVec3::ZERO).any() || at.cmpge(self.size).any() {
            return None;
        }
        Some((at.x + self.size.x * (at.y + self.size.y * at.z)) as usize)
    }

    /// The chunks a walk from the chunk at `eye` reaches through open
    /// faces (see the module docs). Chunks in the grid that aren't loaded
    /// count as open throughout: what's loaded is the land around the
    /// player wherever it is, so the sky between the camera and distant
    /// land isn't, nor the rock under it, and seeing through rock only
    /// draws more. The eye's own chunk is reached and open throughout, whatever
    /// it holds, so the camera in a wall still sees out. A chunk reached
    /// again through another face is walked on from that face too, so
    /// every way into it counts, not just the first.
    pub fn reach(&self, eye: IVec3) -> Reached<'_> {
        let mut entered = vec![0u8; self.cells.len()];
        let mut queue = VecDeque::new();
        // Walked by `x`, layer and `z`.
        let Some(layer) = self.layer(eye.y) else {
            return Reached {
                grid: self,
                entered,
            };
        };
        let eye = IVec3::new(eye.x, layer, eye.z);
        if let Some(i) = self.index_at(eye) {
            entered[i] = 1 << 6;
        }
        // A path never reverses on any axis, so the directions it
        // took depend only on its endpoint. Every step increases
        // Manhattan distance by one. FIFO therefore collects *all*
        // entrances before a cell is popped, even if a later entrance
        // is the only one that can see a particular exit.
        queue.push_back((eye, None::<usize>, 0u8));
        while let Some((coord, index, taken)) = queue.pop_front() {
            let (open, entrances) = if let Some(i) = index {
                (self.cells[i].unwrap_or(ChunkOpenings::OPEN), entered[i])
            } else {
                // The eye can also start just outside the horizontal box.
                (ChunkOpenings::OPEN, 0)
            };
            if open == ChunkOpenings::CLOSED {
                continue;
            }
            for (face, step) in FACES.iter().enumerate() {
                if taken & (1 << opposite(face)) != 0 {
                    continue;
                }
                if open != ChunkOpenings::OPEN
                    && !(0..6).any(|by| entrances & (1 << by) != 0 && open.connects(by, face))
                {
                    continue;
                }
                let next = coord + *step;
                let Some(i) = self.index_at(next) else {
                    continue;
                };
                if entered[i] == 0 {
                    queue.push_back((next, Some(i), taken | 1 << face));
                }
                entered[i] |= 1 << opposite(face);
            }
        }
        Reached {
            grid: self,
            entered,
        }
    }
}

/// [`Grid::reach`] from `eye`, with `openings` giving each loaded chunk's
/// openings in the box from `min` to `max`, for tests.
#[cfg(test)]
fn reach(
    eye: IVec3,
    openings: impl Fn(IVec3) -> Option<ChunkOpenings>,
) -> bevy::platform::collections::HashSet<IVec3> {
    let (min, max) = (IVec3::splat(-2), IVec3::splat(12));
    let coords: Vec<IVec3> = (min.z..=max.z)
        .flat_map(|z| {
            (min.y..=max.y).flat_map(move |y| (min.x..=max.x).map(move |x| IVec3::new(x, y, z)))
        })
        .collect();
    let grid = Grid::of(coords.iter().filter_map(|&c| Some((c, openings(c)?))));
    let reached = grid.reach(eye);
    coords.into_iter().filter(|&c| reached.get(c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::platform::collections::HashSet;
    use defaria_core::content::{BlockState, block, fixture};

    // Reference walk: queue each incoming face separately instead of
    // combining entrances before expanding the cell.
    impl Grid {
        fn reference_reach(&self, eye: IVec3) -> Reached<'_> {
            let mut entered = vec![0u8; self.cells.len()];
            let mut queue = VecDeque::new();
            // Walked by `x`, layer and `z`.
            let Some(layer) = self.layer(eye.y) else {
                return Reached {
                    grid: self,
                    entered,
                };
            };
            let eye = IVec3::new(eye.x, layer, eye.z);
            if let Some(i) = self.index_at(eye) {
                entered[i] = 1 << 6;
            }
            // Each step: the chunk, the face it was entered by (none for the
            // eye's) and the directions taken to get there.
            queue.push_back((eye, None::<usize>, 0u8));
            while let Some((coord, by, taken)) = queue.pop_front() {
                let open = match by {
                    None => ChunkOpenings::OPEN,
                    Some(_) => self
                        .index_at(coord)
                        .and_then(|i| self.cells[i])
                        .unwrap_or(ChunkOpenings::OPEN),
                };
                for (face, step) in FACES.iter().enumerate() {
                    // Never back against a direction already taken.
                    if taken & (1 << opposite(face)) != 0 {
                        continue;
                    }
                    if let Some(by) = by
                        && !open.connects(by, face)
                    {
                        continue;
                    }
                    let next = coord + *step;
                    let Some(i) = self.index_at(next) else {
                        continue;
                    };
                    let into = opposite(face);
                    if entered[i] & (1 << into) != 0 || entered[i] & (1 << 6) != 0 {
                        continue;
                    }
                    entered[i] |= 1 << into;
                    queue.push_back((next, Some(into), taken | 1 << face));
                }
            }
            Reached {
                grid: self,
                entered,
            }
        }
    }

    #[test]
    fn entry_faces_match_the_path_walk() {
        let mut seed = 47u32;
        for _ in 0..32 {
            let mut chunks = Vec::new();
            for z in -3..=3 {
                for y in [-1000, -1, 0, 1, 1000] {
                    for x in -3..=3 {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        let open = match seed % 5 {
                            0 => continue,
                            1 => ChunkOpenings::OPEN,
                            2 => ChunkOpenings::CLOSED,
                            _ => ChunkOpenings((seed >> 17) as u16),
                        };
                        chunks.push((IVec3::new(x, y, z), open));
                    }
                }
            }
            let grid = Grid::of(chunks.iter().copied());
            for eye in [
                IVec3::ZERO,
                IVec3::new(-3, -1000, 3),
                IVec3::new(2, 500, -2),
                IVec3::new(4, 1, 0),
                IVec3::new(0, 0, -4),
            ] {
                assert_eq!(
                    grid.reach(eye).entered,
                    grid.reference_reach(eye).entered,
                    "{eye}"
                );
            }
        }
    }

    fn open(state: BlockState) -> bool {
        !fixture().state(state).is_opaque()
    }

    /// Chunks that aren't loaded between the camera and land further off
    /// (the sky over a valley) don't hide it: the walk goes through them.
    #[test]
    fn the_walk_goes_through_what_isnt_loaded() {
        let reached = reach(IVec3::ZERO, |c| {
            (c.x < 2 || c.x > 4).then_some(ChunkOpenings::OPEN)
        });
        assert!(reached.contains(&IVec3::new(7, 0, 0)));
        assert!(reached.contains(&IVec3::new(7, -2, 3)));
    }

    /// Land far below the camera, with nothing loaded between, is
    /// reached through the gap, and the gap is one layer of the grid, not
    /// a layer a height.
    #[test]
    fn a_gap_of_sky_is_one_layer() {
        let land = (-2..=2).flat_map(|x| (-2..=2).map(move |z| IVec3::new(x, 0, z)));
        let camera = (-1..=1).flat_map(|x| (-1..=1).map(move |z| IVec3::new(x, 1000, z)));
        let chunks: Vec<(IVec3, ChunkOpenings)> = land
            .chain(camera)
            .map(|c| (c, ChunkOpenings::OPEN))
            .collect();
        let grid = Grid::of(chunks.iter().copied());
        assert_eq!(grid.size.y, 3, "land, the gap and the camera's");
        let reached = grid.reach(IVec3::new(0, 1000, 0));
        assert!(reached.get(IVec3::new(2, 0, -2)));
        assert!(reached.get(IVec3::new(0, 0, 0)));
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

    /// A chunk reached first through a face that leads nowhere is still
    /// walked on from a second way in: here the chunk diagonally above has
    /// a floor across it, closed from below, but open from the side to the
    /// chunk beyond.
    #[test]
    fn every_way_into_a_chunk_counts() {
        let floor = IVec3::new(1, 1, 0);
        let beyond = IVec3::new(2, 1, 0);
        // The floor chunk sees between every face but its bottom.
        let mut sides = 0u16;
        for a in 0..6 {
            for b in a + 1..6 {
                if a != 2 && b != 2 {
                    sides |= ChunkOpenings::bit(a, b);
                }
            }
        }
        let openings = move |c: IVec3| {
            if c.cmplt(IVec3::ZERO).any() || c.cmpgt(IVec3::new(3, 1, 0)).any() {
                return None;
            }
            Some(match c {
                c if c == floor => ChunkOpenings(sides),
                c if c == IVec3::new(2, 0, 0) || c == IVec3::new(3, 0, 0) => ChunkOpenings::CLOSED,
                _ => ChunkOpenings::OPEN,
            })
        };
        let reached = reach(IVec3::ZERO, openings);
        assert!(reached.contains(&beyond), "{reached:?}");
        assert!(reached.contains(&IVec3::new(3, 1, 0)), "{reached:?}");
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
            EyeView,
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

    /// While the local player flies through blocks, every chunk is
    /// drawn, even from inside a solid one, and culling comes back when
    /// it stops.
    #[test]
    fn flying_through_blocks_draws_every_chunk() {
        use bevy::math::DVec3;
        use defaria_core::player::{Look, local_player};
        use defaria_core::testing::{ChunkMapPlugin, insert_chunk};
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ChunkMapPlugin, ChunkCullingPlugin))
            .insert_resource(fixture().clone());
        // The camera inside a wall of rock, air either side of it.
        app.world_mut().spawn((
            EyeView,
            GlobalTransform::from_translation(Vec3::new(40.0, 8.0, 8.0)),
        ));
        let player = app
            .world_mut()
            .spawn(local_player(DVec3::ZERO, Look::default()))
            .id();
        for x in [0, 1, 3, 4] {
            let block = if (1..4).contains(&x) {
                block("stone")
            } else {
                BlockState::AIR
            };
            insert_chunk(
                &mut app,
                IVec3::new(x, 0, 0),
                (Chunk::filled(block), Visibility::default()),
            );
        }
        app.update();
        let hidden = |app: &App| app.world().resource::<CullingStats>().hidden;
        assert_eq!(hidden(&app), 0, "the eye chunk has not arrived");
        let rock = insert_chunk(
            &mut app,
            IVec3::X * 2,
            (Chunk::filled(block("stone")), Visibility::default()),
        );
        app.update();
        assert_eq!(hidden(&app), 0, "the rendered eye is in rock");
        // In the same chunk but now standing in a pocket of air.
        app.world_mut()
            .get_mut::<Chunk>(rock)
            .unwrap()
            .set_at(IVec3::splat(8), BlockState::AIR);
        app.update();
        assert_eq!(hidden(&app), 2, "the air beyond the rock either side");
        app.world_mut().get_mut::<Player>(player).unwrap().noclip = true;
        app.update();
        assert_eq!(hidden(&app), 0);
        app.world_mut().get_mut::<Player>(player).unwrap().noclip = false;
        app.update();
        assert_eq!(hidden(&app), 2);
    }

    /// A chunk that loads behind a wall is shown until the walk runs again,
    /// at most [`LOADS_WAIT_FRAMES`] later, then hidden.
    #[test]
    fn loaded_chunks_wait_to_be_walked() {
        use defaria_core::testing::{ChunkMapPlugin, insert_chunk};
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ChunkMapPlugin, ChunkCullingPlugin))
            .insert_resource(fixture().clone());
        let eye = app
            .world_mut()
            .spawn((
                EyeView,
                GlobalTransform::from_translation(Vec3::new(8.0, 8.0, 8.0)),
            ))
            .id();
        for x in 0..3 {
            let block = if x == 2 {
                block("stone")
            } else {
                BlockState::AIR
            };
            insert_chunk(
                &mut app,
                IVec3::new(x, 0, 0),
                (Chunk::filled(block), Visibility::default()),
            );
        }
        app.update();
        let behind = insert_chunk(
            &mut app,
            IVec3::new(3, 0, 0),
            (Chunk::filled(BlockState::AIR), Visibility::default()),
        );
        let hidden =
            |app: &App| *app.world().get::<Visibility>(behind).unwrap() == Visibility::Hidden;
        let mut frames = 0;
        while !hidden(&app) {
            app.update();
            frames += 1;
            assert!(frames <= LOADS_WAIT_FRAMES + 2, "never hidden");
        }
        assert!(frames > 1, "walked at once");

        // A pending load must not delay a camera crossing or a jump.
        let far = insert_chunk(
            &mut app,
            IVec3::X * 4,
            (Chunk::filled(BlockState::AIR), Visibility::default()),
        );
        let move_eye = |app: &mut App, x| {
            *app.world_mut().get_mut::<GlobalTransform>(eye).unwrap() =
                GlobalTransform::from_translation(Vec3::new(x, 8.0, 8.0));
            app.update();
        };
        move_eye(&mut app, 31.99);
        assert_eq!(
            *app.world().get::<Visibility>(far).unwrap(),
            Visibility::Hidden,
            "crossing into the next air chunk walks the pending load"
        );
        assert!(hidden(&app));
        move_eye(&mut app, 32.0);
        assert!(!hidden(&app), "opaque eye shows everything");
        move_eye(&mut app, 64.0);
        assert!(!hidden(&app), "on the far side");
        insert_chunk(
            &mut app,
            IVec3::X * 5,
            (Chunk::filled(BlockState::AIR), Visibility::default()),
        );
        move_eye(&mut app, 8.0);
        assert!(hidden(&app), "back behind the wall");
    }
}
