//! Caves seen from the land: the chunks under it next to what the sky
//! lights.
//!
//! Beyond the box around a player only the land is loaded, each column's
//! band (`bands`), from a chunk under the lowest surface of it and the
//! columns around it. A cave mouth in a hillside is in the land, but the
//! tunnel behind it runs on under the hill, below the band, so a chunk of
//! the tunnel in the band had a neighbour that wasn't loaded and couldn't
//! be drawn (a chunk is drawn once all 26 around it are loaded): from
//! outside, the sky showed through the mouth until the box came near.
//!
//! The sky's light shows what's seen from outside: a loaded chunk with any
//! sky light in it and a neighbour under the land is the lit edge of a
//! cave, and every chunk under the land within [`CAVE_REACH`] of it is
//! loaded with the land, so it's drawn, and the dark stretch after it too
//! rather than a hole there. As they load, their light shows whether the
//! cave goes on lit, out to [`CAVE_DEPTH`] chunks under the land (a shaft
//! straight down stays lit all the way). A chunk that holds the land's
//! surface never counts: the band has everything around it.

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use super::{ChunkUnloaded, Chunks};
use defaria_core::{
    light::{ChunkLight, SKY},
    world::ChunkCoord,
};

/// How far under a column's land, in chunks, a cave the sky lights is
/// loaded with it.
pub const CAVE_DEPTH: i32 = 4;

/// How far from a lit chunk beside the rock under the land, in chunks,
/// what's under the land is loaded with it: one for it to be drawn, and
/// one more so the chunks after it are drawn too, dark.
pub const CAVE_REACH: i32 = 2;

/// The chunks under the land beside what the sky lights, from what's
/// loaded.
#[derive(Default)]
pub(super) struct Caves {
    /// The loaded chunks with sky light in them.
    lit: HashSet<IVec3>,
    /// The chunks under the land to load with it.
    chunks: HashSet<IVec3>,
    /// `lit` changed since `chunks` was worked out.
    dirty: bool,
}

impl Caves {
    /// Whether `chunk` is under the land and loaded with it.
    pub fn contains(&self, chunk: IVec3) -> bool {
        self.chunks.contains(&chunk)
    }

    /// The chunks under the land loaded with it, in no order.
    pub fn iter(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.chunks.iter().copied()
    }

    /// Takes in whether a loaded chunk has sky light in it.
    fn light(&mut self, chunk: IVec3, lit: bool) {
        self.dirty |= match lit {
            true => self.lit.insert(chunk),
            false => self.lit.remove(&chunk),
        };
    }

    /// Works the chunks out again if what's lit changed, or `land_moved`
    /// (the bands), given each column's `low` level (the lowest of its
    /// land, as `bands::Bands::levels` says, if known). Says whether they
    /// changed.
    pub fn find(&mut self, land_moved: bool, low: impl Fn(IVec2) -> Option<i32>) -> bool {
        if !self.dirty && !land_moved {
            return false;
        }
        self.dirty = false;
        let mut lows: HashMap<IVec2, Option<i32>> = HashMap::default();
        let mut under = |chunk: IVec3| {
            let low = *lows.entry(chunk.xz()).or_insert_with(|| low(chunk.xz()));
            low.is_some_and(|low| chunk.y < low)
        };
        let reach = -CAVE_REACH..=CAVE_REACH;
        let mut cube = Vec::new();
        for x in reach.clone() {
            for y in reach.clone() {
                cube.extend(reach.clone().map(|z| IVec3::new(x, y, z)));
            }
        }
        let mut chunks = HashSet::new();
        for &lit in &self.lit {
            if !ChunkCoord(lit).neighbours().any(|n| under(n.0)) {
                continue;
            }
            for &offset in &cube {
                let chunk = lit + offset;
                // Under the land, and no more than the depth.
                if under(chunk) && !under(chunk + IVec3::Y * CAVE_DEPTH) {
                    chunks.insert(chunk);
                }
            }
        }
        let changed = chunks != self.chunks;
        self.chunks = chunks;
        changed
    }
}

/// Whether the sky lights any voxel of a chunk.
pub fn sky_lit(light: &ChunkLight) -> bool {
    match light.levels().uniform() {
        Some(uniform) => uniform.get(SKY) > 0,
        None => light.levels().iter().any(|light| light.get(SKY) > 0),
    }
}

/// Keeps [`Caves`]' lit chunks in step with the loaded chunks' light.
pub(super) fn see_the_sky_in_chunks(
    changed: Query<(&ChunkCoord, &ChunkLight), Changed<ChunkLight>>,
    mut unloaded: MessageReader<ChunkUnloaded>,
    mut chunks: ResMut<Chunks>,
) {
    let caves = &mut chunks.bands.caves;
    for ChunkUnloaded(coord) in unloaded.read() {
        caves.light(coord.0, false);
    }
    for (coord, light) in &changed {
        caves.light(coord.0, sky_lit(light));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::light::Light;

    fn sky(level: u8) -> Light {
        Light::new(level, [0; 3])
    }

    #[test]
    fn a_chunk_is_lit_with_any_sky_light_in_it() {
        assert!(sky_lit(&ChunkLight::uniform(sky(15))));
        let mut light = ChunkLight::uniform(Light::new(0, [15, 0, 0]));
        assert!(!sky_lit(&light), "block light isn't the sky's");
        light.set_at(IVec3::new(3, 0, 15), sky(1));
        assert!(sky_lit(&light));
    }

    /// A lit chunk beside the rock under the land takes in what's under
    /// it within the reach, no deeper than `CAVE_DEPTH`; one in the land
    /// takes in nothing; going dark, it lets it go.
    #[test]
    fn a_lit_chunk_beside_the_rock_under_the_land_takes_it_in() {
        let mut caves = Caves::default();
        // The land from level 0 up in columns x < 2, from level 4 beyond:
        // a hill, its foot's band reaching in under it.
        let low = |column: IVec2| Some(if column.x < 2 { 0 } else { 4 });
        // In the land, with the land all around: nothing.
        caves.light(IVec3::new(0, 1, 0), true);
        assert!(!caves.find(false, low));
        assert_eq!(caves.iter().count(), 0);
        // In the hill's foot, beside the rock under the hill.
        let tunnel = IVec3::new(1, 2, 0);
        caves.light(tunnel, true);
        assert!(caves.find(false, low));
        assert!(caves.contains(IVec3::new(2, 2, 0)));
        assert!(caves.contains(IVec3::new(3, 0, 2)), "two further");
        assert!(!caves.contains(IVec3::new(4, 2, 0)));
        assert!(!caves.contains(IVec3::new(1, 2, 0)), "the band has it");
        assert!(!caves.contains(IVec3::new(2, 4, 0)), "the land");
        // Nothing changed: nothing to do.
        assert!(!caves.find(false, low));
        // A shaft straight down goes as deep as the depth, no further.
        for y in -1..=1 {
            caves.light(IVec3::new(2, y, 0), true);
        }
        caves.find(false, low);
        assert!(caves.contains(IVec3::new(2, 0, 0)));
        assert!(!caves.contains(IVec3::new(2, -1, 0)));
        // A column whose land isn't known takes in nothing.
        assert!(caves.find(true, |_| None));
        assert_eq!(caves.iter().count(), 0);
        // Dark again (or unloaded), it goes.
        caves.find(true, low);
        caves.light(tunnel, false);
        for y in -1..=1 {
            caves.light(IVec3::new(2, y, 0), false);
        }
        assert!(caves.find(false, low));
        assert_eq!(caves.iter().count(), 0);
    }
}
