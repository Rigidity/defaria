//! Where sky light comes from, in a world with no top.
//!
//! Inside the loaded chunks, sky light spreads like any other light (see
//! `propagate`). The one thing the loaded chunks can't say is what's above
//! them: when the chunk above a chunk isn't loaded, does full sky light
//! shine down into its top layer? [`OutsideSky`] answers that, and it's the
//! only place that decides it: the flood fill, the chunks lit on loading
//! tasks and the light updates on loading, unloading and editing all ask
//! it.
//!
//! A world being played asks the surface tracker
//! ([`super::surface::SurfaceTracker`]), which knows where the sky stops
//! in every column, loaded or not, from the save and the generator:
//! streaming inserts it as the [`Sky`] when the world opens. Its answers
//! change as chunks above change, and the light is told (see
//! `light::track_surface`). [`AssumeOpenSky`], open sky above whatever's
//! loaded, is the default, for apps with no world (the test patch).

use std::sync::Arc;

use bevy::prelude::*;

/// Answers whether sky light comes down into a chunk from the unloaded
/// world above it.
pub trait OutsideSky: Send + Sync {
    /// Whether full sky light shines down into the top voxel of column
    /// `(x, z)` (chunk-local, 0 to 15) of the chunk at `chunk`, when the
    /// chunk above it isn't loaded.
    ///
    /// When an answer changes while the column is in use, the light must
    /// be told: see `LightQueue::outside_sky_changed`.
    fn shines_into(&self, chunk: IVec3, x: i32, z: i32) -> bool;
}

/// The answers of an [`OutsideSky`] for each column of a chunk's top
/// layer, a bit each, `x` fastest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SkyMask([u64; 4]);

impl SkyMask {
    /// `sky`'s answers for `chunk`.
    pub fn of(sky: &dyn OutsideSky, chunk: IVec3) -> Self {
        let mut mask = Self::default();
        for z in 0..16 {
            for x in 0..16 {
                if sky.shines_into(chunk, x, z) {
                    let i = (z * 16 + x) as usize;
                    mask.0[i / 64] |= 1 << (i % 64);
                }
            }
        }
        mask
    }

    pub fn shines_into(&self, x: i32, z: i32) -> bool {
        let i = (z * 16 + x) as usize;
        self.0[i / 64] & 1 << (i % 64) != 0
    }
}

/// A chunk lit on a loading task, and the answers its light was worked out
/// with ([`Snapshot`]), so the answers that changed before it spawned are
/// put right then.
#[derive(Component, Debug, Clone, Copy)]
pub struct SkyAtLoad(pub SkyMask);

/// An [`OutsideSky`] that answers for one chunk from a [`SkyMask`] taken
/// before, and as `sky` does for the rest: so a chunk lit on a task is lit
/// by the answers it records, even if they change meanwhile.
pub struct Snapshot<'a> {
    pub chunk: IVec3,
    pub mask: SkyMask,
    pub sky: &'a dyn OutsideSky,
}

impl OutsideSky for Snapshot<'_> {
    fn shines_into(&self, chunk: IVec3, x: i32, z: i32) -> bool {
        if chunk == self.chunk {
            self.mask.shines_into(x, z)
        } else {
            self.sky.shines_into(chunk, x, z)
        }
    }
}

/// Whatever isn't loaded above a chunk is open sky: so caves that reach
/// the top of the loaded chunks are lit, and blocks above them cast no
/// shadow until they load. For apps without a world to track.
#[derive(Debug, Clone, Copy, Default)]
pub struct AssumeOpenSky;

impl OutsideSky for AssumeOpenSky {
    fn shines_into(&self, _: IVec3, _: i32, _: i32) -> bool {
        true
    }
}

/// The world's [`OutsideSky`], shared with the loading tasks.
#[derive(Resource, Clone)]
pub struct Sky(pub Arc<dyn OutsideSky>);

impl Default for Sky {
    fn default() -> Self {
        Self(Arc::new(AssumeOpenSky))
    }
}

impl std::ops::Deref for Sky {
    type Target = dyn OutsideSky;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}
