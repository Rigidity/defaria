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
/// loaded, kept up to date a chunk at a time: a chunk's light changing
/// looks at it alone, and the land moving at the lit chunks near it.
#[derive(Default)]
pub(super) struct Caves {
    /// The loaded chunks with sky light in them, by column.
    lit: HashMap<IVec2, HashSet<i32>>,
    /// The lit edges of caves, each with the chunks it takes in.
    edges: HashMap<IVec3, Vec<IVec3>>,
    /// The chunks taken in, each with how many edges take it in.
    chunks: HashMap<IVec3, u32>,
    /// A chunk was taken in or let go since [`Self::take_changed`].
    changed: bool,
}

impl Caves {
    /// Whether `chunk` is under the land and loaded with it.
    pub fn contains(&self, chunk: IVec3) -> bool {
        self.chunks.contains_key(&chunk)
    }

    /// The chunks under the land loaded with it, in no order.
    pub fn iter(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.chunks.keys().copied()
    }

    /// Whether a chunk was taken in or let go since this was last asked.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Takes in whether a loaded chunk has sky light in it, given whether
    /// a chunk is `under` the land (as far as the land is known), and
    /// looks again at whether it's a cave's lit edge.
    pub fn light(&mut self, chunk: IVec3, lit: bool, under: &mut impl FnMut(IVec3) -> bool) {
        let column = self.lit.entry(chunk.xz()).or_default();
        let was = match lit {
            true => !column.insert(chunk.y),
            false => column.remove(&chunk.y),
        };
        if column.is_empty() {
            self.lit.remove(&chunk.xz());
        }
        if was != lit {
            self.look_at(chunk, lit, under);
        }
    }

    /// Looks again at the lit chunks near `columns`, whose land moved
    /// (or was forgotten): which chunks are under the land there changed.
    pub fn land_moved(
        &mut self,
        columns: impl IntoIterator<Item = IVec2>,
        under: &mut impl FnMut(IVec3) -> bool,
    ) {
        // A chunk's being under the land goes by the columns around it,
        // and an edge by the chunks around it and those within the reach.
        let near = CAVE_REACH + 2;
        let mut lit = HashSet::new();
        for column in columns {
            for dx in -near..=near {
                for dz in -near..=near {
                    let at = column + IVec2::new(dx, dz);
                    if let Some(ys) = self.lit.get(&at) {
                        lit.extend(ys.iter().map(|&y| IVec3::new(at.x, y, at.y)));
                    }
                }
            }
        }
        for chunk in lit {
            self.look_at(chunk, true, under);
        }
    }

    /// Works out whether `chunk` (lit or not) is a cave's lit edge, and
    /// what it takes in.
    fn look_at(&mut self, chunk: IVec3, lit: bool, under: &mut impl FnMut(IVec3) -> bool) {
        let edge = lit && ChunkCoord(chunk).neighbours().any(|n| under(n.0));
        let taken = match edge {
            true => {
                let reach = -CAVE_REACH..=CAVE_REACH;
                let mut taken = Vec::new();
                for x in reach.clone() {
                    for y in reach.clone() {
                        for z in reach.clone() {
                            let at = chunk + IVec3::new(x, y, z);
                            // Under the land, and no more than the depth.
                            if under(at) && !under(at + IVec3::Y * CAVE_DEPTH) {
                                taken.push(at);
                            }
                        }
                    }
                }
                taken
            }
            false => Vec::new(),
        };
        let before = match taken.is_empty() {
            true => self.edges.remove(&chunk),
            false => self.edges.insert(chunk, taken.clone()),
        };
        for at in before.unwrap_or_default() {
            let count = self.chunks.get_mut(&at).expect("counted");
            *count -= 1;
            if *count == 0 {
                self.chunks.remove(&at);
                self.changed = true;
            }
        }
        for at in taken {
            let count = self.chunks.entry(at).or_insert(0);
            self.changed |= *count == 0;
            *count += 1;
        }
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
    let lights = (unloaded.read().map(|ChunkUnloaded(coord)| (coord.0, false))).chain(
        changed
            .iter()
            .map(|(coord, light)| (coord.0, sky_lit(light))),
    );
    chunks.bands.light(lights);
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

    /// The loaded chunks' light is followed as it changes, and an unloaded
    /// chunk isn't lit any more.
    #[test]
    fn the_light_of_loaded_chunks_is_followed() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Chunks>()
            .add_message::<ChunkUnloaded>()
            .add_systems(Update, see_the_sky_in_chunks);
        let lit = |app: &App, chunk: IVec3| {
            let caves = &app.world().resource::<Chunks>().bands.caves;
            caves
                .lit
                .get(&chunk.xz())
                .is_some_and(|ys| ys.contains(&chunk.y))
        };
        let chunk = IVec3::new(1, 2, 3);
        let entity = app
            .world_mut()
            .spawn((ChunkCoord(chunk), ChunkLight::uniform(sky(0))))
            .id();
        app.update();
        assert!(!lit(&app, chunk));
        app.world_mut()
            .entity_mut(entity)
            .insert(ChunkLight::uniform(sky(15)));
        app.update();
        assert!(lit(&app, chunk));
        app.world_mut().despawn(entity);
        app.world_mut()
            .write_message(ChunkUnloaded(ChunkCoord(chunk)));
        app.update();
        assert!(!lit(&app, chunk));
    }

    /// Whether a chunk is under the land, where the land starts at level
    /// 0 in columns x < 2 and at level 4 beyond (`hill`), or nowhere known.
    fn under(hill: bool) -> impl FnMut(IVec3) -> bool {
        move |chunk: IVec3| hill && chunk.y < if chunk.x < 2 { 0 } else { 4 }
    }

    /// A lit chunk beside the rock under the land takes in what's under
    /// it within the reach, no deeper than `CAVE_DEPTH`; one in the land
    /// takes in nothing; going dark (or unloading), it lets it go.
    #[test]
    fn a_lit_chunk_beside_the_rock_under_the_land_takes_it_in() {
        let mut caves = Caves::default();
        let under = &mut under(true);
        // In the land, with the land all around: nothing.
        caves.light(IVec3::new(0, 1, 0), true, under);
        assert!(!caves.take_changed());
        assert_eq!(caves.iter().count(), 0);
        // In the hill's foot (its band reaching in under the hill),
        // beside the rock under the hill.
        let tunnel = IVec3::new(1, 2, 0);
        caves.light(tunnel, true, under);
        assert!(caves.take_changed());
        assert!(caves.contains(IVec3::new(2, 2, 0)));
        assert!(caves.contains(IVec3::new(3, 0, 2)), "two further");
        assert!(!caves.contains(IVec3::new(4, 2, 0)));
        assert!(!caves.contains(IVec3::new(1, 2, 0)), "the band has it");
        assert!(!caves.contains(IVec3::new(2, 4, 0)), "the land");
        // Told again: nothing changes.
        caves.light(tunnel, true, under);
        assert!(!caves.take_changed());
        // A shaft straight down goes as deep as the depth, no further.
        for y in -1..=1 {
            caves.light(IVec3::new(2, y, 0), true, under);
        }
        assert!(caves.contains(IVec3::new(2, 0, 0)));
        assert!(!caves.contains(IVec3::new(2, -1, 0)));
        // Where the land is forgotten, nothing's under it: all goes; known
        // again, it comes back.
        caves.take_changed();
        caves.land_moved([IVec2::new(1, 0)], &mut under_nothing());
        assert!(caves.take_changed());
        assert_eq!(caves.iter().count(), 0);
        caves.land_moved([IVec2::new(1, 0)], under);
        assert!(caves.contains(IVec3::new(2, 2, 0)));
        // Dark again (or unloaded), it goes, though another edge's chunks
        // overlapped it: each counts its own.
        caves.light(tunnel, false, under);
        assert!(caves.contains(IVec3::new(2, 0, 0)), "the shaft's still lit");
        for y in -1..=1 {
            caves.light(IVec3::new(2, y, 0), false, under);
        }
        assert!(caves.take_changed());
        assert_eq!(caves.iter().count(), 0);
        assert!(caves.edges.is_empty());
    }

    fn under_nothing() -> impl FnMut(IVec3) -> bool {
        under(false)
    }
}
