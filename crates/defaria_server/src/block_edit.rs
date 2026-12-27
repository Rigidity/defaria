//! Placing blocks: the last step of a use ([`UseStep::Place`]), placing
//! the block in hand where [`placing_for`] says. What the crosshair
//! targets and where a block goes are `defaria_core::block_edit`, which
//! the client predicts by.

use bevy::prelude::*;

use crate::dropped_item::DroppedItem;
use defaria_core::{
    block_edit::{Placing, placing_for},
    content::{BlockState, Content},
    effect::{BlockEffect, BlockEffectKind},
    game_mode::{GameMode, harvest, use_up},
    hotbar::{ActiveSlot, Hotbar, held},
    inventory::Inventory,
    physics::Body,
    use_action::{UseAction, UseStep},
    world::{RemeshChunks, Voxels},
};

pub struct BlockEditPlugin;

impl Plugin for BlockEditPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DropRng>()
            .add_message::<BlockEffect>()
            .add_message::<Placed>()
            .add_systems(
                Update,
                edit_blocks
                    .in_set(BlockEditSystems)
                    .in_set(UseStep::Place)
                    .before(RemeshChunks),
            );
    }
}

/// The random numbers what blocks drop is rolled from (a SplitMix64
/// state), shared by everything that breaks blocks for a player. Seeded
/// the same every run, so headless runs and tests repeat.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropRng(pub u64);

impl Default for DropRng {
    fn default() -> Self {
        Self(0x0d70_c0de_5eed)
    }
}

/// A player placed a block.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub player: Entity,
    pub pos: IVec3,
    /// What's new in the voxel: the block, or the half it adds.
    pub block: BlockState,
}

/// Where blocks are placed.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockEditSystems;

/// Places the block in hand against the face aimed at, for each use no
/// earlier step claimed, if it can go there and, in survival, the player
/// has one. As the last step, it claims every use it sees, so none
/// outlasts its frame. Bodies are in the way, but not dropped items,
/// which come out on top of the block.
fn edit_blocks(
    mut players: Query<(
        Entity,
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        Option<&mut Inventory>,
        Option<&GameMode>,
    )>,
    content: Res<Content>,
    bodies: Query<&Body, Without<DroppedItem>>,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    mut effects: MessageWriter<BlockEffect>,
    mut placed: MessageWriter<Placed>,
) {
    for (player, mut action, hotbar, active, inventory, mode) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        action.claim();
        let mode = mode.copied().unwrap_or_default();
        let Some(held) = held(hotbar, *active, inventory.as_deref(), mode) else {
            continue;
        };
        let boxes = bodies.iter().map(Body::aabb);
        let Some(Placing {
            pos,
            block,
            added,
            replaced,
        }) = placing_for(&content, &voxels, &using, hotbar, *active, mode, boxes)
        else {
            continue;
        };
        let mut inventory = inventory.map(Mut::into_inner);
        if !use_up(mode, inventory.as_deref_mut(), held) {
            continue;
        }
        // A plant built over goes into the inventory in survival, if it
        // fits (otherwise it's lost, as when it loses its support).
        if let Some(inventory) = inventory {
            let _lost = harvest(mode, inventory, &content, replaced, None, &mut rng.0);
        }
        voxels.set_block(pos, block);
        placed.write(Placed {
            player,
            pos,
            block: added,
        });
        // The block in hand, whichever half of a voxel it went in.
        let Some(state) = content.item_state(held.item).and_then(|item| item.block) else {
            continue;
        };
        effects.write(BlockEffect {
            pos,
            state,
            kind: BlockEffectKind::Placed,
        });
    }
}
