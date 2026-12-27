//! What a chunk's voxels hold that no loaded mod defines: blocks and
//! fluids whose mod is gone, or didn't load. They're no part of the world
//! while it's played (the voxel is what's left: air, the block without
//! its fluid, or, where only a block's material is gone, the block in its
//! default one), but the server keeps them with the chunk, by the names they
//! were saved under, and saves them again, so they're back once a mod
//! defines them. Whatever sets the voxel's block, breaking what's left
//! there included, takes them for good.

use crate::{block_entity::BlockEntityData, world::ChunkArray};

/// What one voxel holds that no loaded mod defines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeptVoxel {
    /// The name its block was saved under, or its two halves', the low
    /// side's first; empty if its block is defined.
    pub block: Vec<String>,
    /// The block's block entity, as it was saved.
    pub entity: Option<BlockEntityData>,
    /// The name its fluid was saved under, and how much of it there is.
    pub fluid: Option<(String, u16)>,
}

impl KeptVoxel {
    /// Whether there's a block here that no loaded mod defines (or two
    /// halves, or one of a material none does), not only a fluid.
    pub fn has_block(&self) -> bool {
        !self.block.is_empty()
    }
}

/// The [`KeptVoxel`]s of a chunk: each kind of them once, and which each
/// voxel has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Kept {
    kinds: Vec<KeptVoxel>,
    /// Each voxel's, as one more than its index in `kinds`; 0 for none.
    at: ChunkArray<u16>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            kinds: Vec::new(),
            at: ChunkArray::Uniform(0),
        }
    }
}

impl Kept {
    pub fn get(&self, index: usize) -> Option<&KeptVoxel> {
        self.kinds.get(self.at.get(index).checked_sub(1)? as usize)
    }

    pub fn set(&mut self, index: usize, voxel: KeptVoxel) {
        let kind = match self.kinds.iter().position(|kind| *kind == voxel) {
            Some(kind) => kind,
            None => {
                self.kinds.push(voxel);
                self.kinds.len() - 1
            }
        };
        self.at.set(index, kind as u16 + 1);
    }

    pub fn forget(&mut self, index: usize) {
        if self.at.get(index) != 0 {
            self.at.set(index, 0);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, &KeptVoxel)> + '_ {
        (self.at.iter().enumerate()).filter_map(|(index, &kind)| {
            Some((index, self.kinds.get(kind.checked_sub(1)? as usize)?))
        })
    }

    pub fn compact(&mut self) {
        self.at.compact();
    }
}
