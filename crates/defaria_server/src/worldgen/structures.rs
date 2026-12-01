//! Structures on the terrain's top: where the planet's `structures` say,
//! a saved box of blocks (`structures/` in a mod) standing on the ground.
//!
//! As with trees, the world is split into square cells (the planet's
//! `structures.cell` blocks across), each with at most one structure,
//! wholly inside it, with the planet's chance. Everything about one
//! (whether it's there, which, how it's turned and where in its cell)
//! comes from the seed and its cell alone, so any chunk can work out
//! every structure reaching into it, and one split across chunks is the
//! same on both sides. It stands on the ground at its middle column,
//! `sink` layers into it, and only on the top: not on bare rock, the
//! shore or under the sea.

use bevy::prelude::*;

use defaria_core::{
    block_entity::BlockEntityData,
    content::{BlockState, Structures},
    perlin::splitmix64,
};

/// One structure, placed.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// Its lowest corner, in the world.
    pub min: IVec3,
    /// What it sets, by world position.
    pub blocks: Vec<(IVec3, BlockState)>,
    pub block_entities: Vec<(IVec3, BlockEntityData)>,
}

impl Placed {
    /// The height of its highest voxel.
    pub fn top(&self) -> i32 {
        self.blocks
            .iter()
            .map(|(pos, _)| pos.y)
            .max()
            .unwrap_or(self.min.y)
    }

    /// Its lowest voxel's height.
    pub fn bottom(&self) -> i32 {
        self.min.y
    }
}

/// Where a planet's structures stand.
pub struct Settlements {
    seed: u64,
    structures: Structures,
}

impl Settlements {
    pub fn new(seed: u64, structures: Structures) -> Self {
        Self {
            // Not the trees' cells.
            seed: seed ^ 0x5157_0c7e,
            structures,
        }
    }

    /// The structures reaching into the columns from `min` to `max`, both
    /// included. `top` gives the ground's height where a structure may
    /// stand on it (none on rock, the shore or under the sea).
    pub fn reaching(
        &self,
        min: IVec2,
        max: IVec2,
        top: impl Fn(i32, i32) -> Option<i32>,
    ) -> Vec<Placed> {
        let cell = self.structures.cell;
        let mut placed = Vec::new();
        for cx in min.x.div_euclid(cell)..=max.x.div_euclid(cell) {
            for cz in min.y.div_euclid(cell)..=max.y.div_euclid(cell) {
                if let Some(structure) = self.in_cell(cx, cz, &top) {
                    let reaches = structure.blocks.iter().any(|(pos, _)| {
                        (min.x..=max.x).contains(&pos.x) && (min.y..=max.y).contains(&pos.z)
                    });
                    if reaches {
                        placed.push(structure);
                    }
                }
            }
        }
        placed
    }

    /// The structure in cell `(cx, cz)`, if it has one.
    fn in_cell(&self, cx: i32, cz: i32, top: &impl Fn(i32, i32) -> Option<i32>) -> Option<Placed> {
        let structures = &self.structures;
        let mut rng = self.seed ^ (cx as u32 as u64) << 32 ^ cz as u32 as u64;
        splitmix64(&mut rng);
        if below(&mut rng, 1000) >= structures.per_thousand {
            return None;
        }
        let total = structures.place.iter().map(|(_, weight)| weight).sum();
        let mut pick = below(&mut rng, total);
        let (feature, _) = structures.place.iter().find(|(_, weight)| {
            let here = pick < *weight;
            pick = pick.saturating_sub(*weight);
            here
        })?;
        let structure = &feature.structure;
        let turns = if feature.turn {
            below(&mut rng, 4) as u8
        } else {
            0
        };
        let size = structure.turned_size(turns);
        let cell = structures.cell;
        let x = cx * cell + below(&mut rng, (cell - size.x + 1) as u64) as i32;
        let z = cz * cell + below(&mut rng, (cell - size.z + 1) as u64) as i32;
        let ground = top(x + size.x / 2, z + size.z / 2)?;
        let min = IVec3::new(x, ground - feature.sink, z);
        let blocks = structure.turned[turns as usize]
            .iter()
            .map(|&(pos, state)| (min + pos, state))
            .collect();
        let block_entities = (structure.block_entities.iter())
            .map(|(pos, data)| (min + structure.turned_pos(*pos, turns), data.clone()))
            .collect();
        Some(Placed {
            min,
            blocks,
            block_entities,
        })
    }
}

/// A random number below `n` (more than 0).
fn below(rng: &mut u64, n: u64) -> u64 {
    splitmix64(rng) % n.max(1)
}
