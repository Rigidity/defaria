//! How much of the world is loaded around each player, and whether it
//! all is yet. Both sides keep these: the server loads by its
//! [`StreamingSettings`] (`defaria_server::streaming` loads, unloads and
//! saves the chunks), and the client draws and fogs by its copy, and
//! counts its own chunks into its [`StreamingStatus`].

use bevy::prelude::*;

/// How much of the world is loaded, and how fast.
///
/// Around each player two things load: a box of chunks around the player
/// in every direction ([`Self::radius`], [`Self::above`],
/// [`Self::below`]), so caves and builds nearby are there, and further
/// out, in each column within [`Self::surface`] chunks, the land itself:
/// from just under its surface up to the top of what's on it, wherever
/// that is, from the server's surface tracker. So from a summit the
/// valleys are there and from a valley the peaks, while the rock under
/// the land and the sky over it aren't loaded at all.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct StreamingSettings {
    /// Chunks within this many chunks of a loader sideways (a circle) and
    /// [`Self::above`] and [`Self::below`] are loaded, and drawn to one
    /// chunk less.
    pub radius: i32,
    /// How many chunks above a loader's are loaded.
    pub above: i32,
    /// How many chunks below a loader's are loaded.
    pub below: i32,
    /// How far sideways (chunks, a circle) the box around a player
    /// reaches while its eyes are underground (`light::underground`), where
    /// only the box is loaded below the land and the fog closes in to it:
    /// a roomier view in caves, loaded only while the player is in one.
    /// Never less than [`Self::radius`].
    pub underground: i32,
    /// How far sideways (chunks, a circle) a player loads the land's
    /// surface, from just under it to the top of what's on it, whatever
    /// its height; 0 for none, only the box around the player.
    pub surface: i32,
    /// How far sideways (chunks, a circle) from a player the world is
    /// simulated: fluid flows, machines and networks run, blocks get
    /// their random and scheduled ticks. Further out, the chunks are
    /// loaded and drawn but frozen, as if unloaded, until a player comes
    /// near (see `defaria_server::simulation`); chunk loader blocks keep
    /// their own patches simulated wherever they are.
    pub simulation: i32,
    /// The most levels of distant land the server makes for a player
    /// beyond the land's chunks, each reaching twice as far at half the
    /// detail (see `far`); 0 for none. Each player asks for as many as
    /// their settings say, none by default; the client's copy is unused
    /// (it draws what the server says it sends).
    pub far: u8,
    /// How much further out a chunk can get before it unloads.
    pub unload_margin: i32,
    /// Chunks being loaded or generated at once.
    pub max_loading: usize,
    /// Most loaded chunks spawned (and lit) in one frame.
    pub spawns_per_frame: usize,
    /// Chunks unloaded (and saved) a frame, the furthest first, when that
    /// keeps up: at least this many, or [`Self::unload_frames`]'s share.
    pub unloads_per_frame: usize,
    /// Chunks out of reach are unloaded over about this many frames, or
    /// [`Self::unloads_per_frame`] a frame if that's more, so however fast
    /// the loader moves, the chunks waiting to unload don't pile up.
    pub unload_frames: usize,
    /// Seconds between saves of the edited chunks.
    pub autosave_seconds: f32,
}

impl Default for StreamingSettings {
    fn default() -> Self {
        Self {
            radius: 4,
            above: 4,
            below: 4,
            underground: 8,
            surface: 24,
            simulation: 8,
            far: 3,
            unload_margin: 2,
            max_loading: 64,
            spawns_per_frame: 24,
            unloads_per_frame: 16,
            unload_frames: 30,
            autosave_seconds: 30.0,
        }
    }
}

impl StreamingSettings {
    /// The settings with the land loaded `radius` chunks out, and the box
    /// around the player no wider than that: what `--radius` sets.
    pub fn out_to(radius: i32) -> Self {
        let default = Self::default();
        Self {
            radius: default.radius.min(radius),
            underground: default.underground.min(radius),
            surface: radius,
            simulation: default.simulation.min(radius),
            ..default
        }
    }

    /// How far out anything is drawn, in chunks: the land's radius, or the
    /// box's if that's wider.
    pub fn view_radius(&self) -> i32 {
        self.radius.max(self.surface)
    }

    /// How far out the land is drawn at all, in chunks: to the furthest
    /// level of distant land ([`crate::far`]), or [`Self::view_radius`]
    /// without.
    pub fn far_radius(&self) -> i32 {
        match (self.surface, self.far) {
            (surface, far) if surface > 0 && far > 0 => {
                crate::far::radius(surface, far.min(crate::far::MAX_LEVELS))
            }
            _ => self.view_radius(),
        }
    }

    /// Whether a chunk `offset` from a player's loader's chunk is within
    /// its simulation distance ([`Self::simulation`]): sideways, at any
    /// height.
    pub fn simulates(&self, offset: IVec3) -> bool {
        let (x, z, r) = (offset.x as i64, offset.z as i64, self.simulation as i64);
        x * x + z * z <= r * r
    }

    /// How many of `waiting` chunks out of reach unload this frame.
    pub fn unloads_this_frame(&self, waiting: usize) -> usize {
        self.unloads_per_frame
            .max(waiting.div_ceil(self.unload_frames.max(1)))
    }

    /// What a player's loader reaches with its eyes underground: the box
    /// [`Self::underground`] wide, and the surface as ever.
    pub fn reach_underground(&self) -> Reach {
        Reach {
            radius: self.underground.max(self.radius),
            ..self.reach()
        }
    }

    /// What a player's loader reaches: the settings' box, and the
    /// surface out to [`Self::surface`].
    pub fn reach(&self) -> Reach {
        Reach {
            radius: self.radius,
            above: self.above,
            below: self.below,
            surface: self.surface,
        }
    }

    /// Whether a chunk `offset` from a player's loader's chunk is within
    /// its box, `extra` chunks further out than what's loaded.
    pub fn reaches(&self, offset: IVec3, extra: i32) -> bool {
        self.reach().reaches(offset, extra)
    }

    /// Whether a chunk `offset` from a loader's chunk is one chunk in from
    /// the edge of what's loaded, where chunks are drawn: a chunk is only
    /// drawn once all its neighbours are loaded (see
    /// [`AwaitingNeighbours`](crate::world::AwaitingNeighbours)).
    ///
    /// Only nearly: a few chunks this counts, on the circle's diagonal edges,
    /// have a neighbour outside the loaded circle and are never drawn. The
    /// fog's cylinder keeps a chunk clear of the edge, so they don't reach
    /// it.
    pub fn drawn(&self, offset: IVec3) -> bool {
        self.reaches(offset, -1)
    }

    /// The levels, relative to a loader's chunk, that can be drawn.
    pub fn drawn_levels(&self) -> std::ops::RangeInclusive<i32> {
        1 - self.below..=self.above - 1
    }
}

/// The furthest a chunk loader block (`loads_chunks`) reaches: each one's
/// patch is simulated in full, so one can't load a player's area.
pub const MAX_LOADER_RADIUS: i32 = 4;

/// How far around its chunk a loader loads: a cylinder of chunks,
/// `radius` chunks sideways (a circle), `above` chunks up and `below`
/// down (its box), and the land's surface in the columns within `surface`
/// chunks sideways, whatever its height (none for 0). Where the surface
/// is, only the server knows (`defaria_server::streaming`).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reach {
    pub radius: i32,
    pub above: i32,
    pub below: i32,
    pub surface: i32,
}

impl Reach {
    /// `radius` chunks every way: sideways, up and down, and no surface
    /// beyond.
    pub fn round(radius: i32) -> Self {
        Self {
            radius,
            above: radius,
            below: radius,
            surface: 0,
        }
    }

    /// Whether a chunk `offset` from the loader's chunk is within its box,
    /// `extra` chunks further out than what's loaded.
    pub fn reaches(&self, offset: IVec3, extra: i32) -> bool {
        // In i64: a long jump makes the offset too big to square in i32.
        let radius = (self.radius + extra) as i64;
        let (x, z) = (offset.x as i64, offset.z as i64);
        x * x + z * z <= radius * radius
            && (-self.below - extra..=self.above + extra).contains(&offset.y)
    }

    /// The chunks of its box a loader in chunk `center` loads, without
    /// the margin chunks stay loaded in once it moves on.
    pub fn window(self, center: IVec3) -> impl Iterator<Item = IVec3> {
        let (radius, levels) = (self.radius, -self.below..=self.above);
        (-radius..=radius)
            .flat_map(move |x| {
                let levels = levels.clone();
                (-radius..=radius)
                    .flat_map(move |z| levels.clone().map(move |y| IVec3::new(x, y, z)))
            })
            .filter(move |&offset| self.reaches(offset, 0))
            .map(move |offset| center + offset)
    }
}

/// Whether everything the loaders that draw want is loaded and lit (and drawn, where the
/// chunks are drawn: drawing unsettles it after [`StreamingStatusSystems`]
/// while chunks wait for their meshes), and what they don't want (past
/// the margin) unloaded.
#[derive(Resource, Reflect, Debug, Clone, Default)]
#[reflect(Resource)]
pub struct StreamingStatus {
    pub settled: bool,
    /// Every loaded chunk, drawn or not.
    pub loaded_chunks: usize,
    /// Of those, the ones only loaders that don't draw reach (chunk
    /// loaders keeping machines running), which are never drawn, so
    /// [`Self::settled`] doesn't wait for them. Only the server counts
    /// these; the client has only what it draws.
    pub undrawn_chunks: usize,
}

/// Give up if the world hasn't finished loading this many frames into a
/// headless `settle` (or the start), or a test's. Only a guard against a hang: loading is on
/// other threads, so how many frames it takes depends on the machine. The
/// mountains at the full render distance take about 1,900 here, and CI's
/// less optimized build, on fewer cores, takes more.
pub const SETTLE_TIMEOUT_FRAMES: u32 = 12_000;

/// Where [`StreamingStatus`] is worked out, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct StreamingStatusSystems;

#[cfg(test)]
mod tests {
    use super::*;

    /// `--radius` sets how far the land loads, and keeps the box around
    /// the player no wider than that.
    #[test]
    fn out_to_sets_the_lands_radius() {
        let wide = StreamingSettings::out_to(16);
        assert_eq!((wide.radius, wide.surface, wide.simulation), (4, 16, 8));
        assert_eq!(wide.view_radius(), 16);
        let narrow = StreamingSettings::out_to(2);
        assert_eq!(
            (narrow.radius, narrow.surface, narrow.simulation),
            (2, 2, 2)
        );
        let none = Reach::round(3);
        assert_eq!(none.surface, 0);
    }
}
