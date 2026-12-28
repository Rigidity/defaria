//! Taking a block up with what it holds, and putting it down again (what's
//! kept, and where, is `defaria_core::inventory::packed`).
//!
//! - **Breaking:** a block with a block entity that gives an item placing
//!   the same block gives it with what the block entity holds in it: every
//!   part that says it goes along ([`BlockEntityPart::taking`]) and isn't as
//!   a new one's is, so an empty crate is a plain one. One that gives no
//!   such item (its `drops` say so) spills what it holds, as one does that
//!   isn't broken but replaced. One that loses its support is left lying
//!   with what it held.
//! - What a player can't carry with everything in it, they can't break, nor
//!   start to: no hit does anything ([`Blocked::TooHeavy`]). Every hit
//!   checks, as a tube may be filling it.
//! - **Placing:** the block entity starts with what was kept
//!   ([`PlacedContents`]).
//!
//! Nothing's ever in two places or none: what's in the block is read, given
//! to the player and emptied in one go, with no other system between
//! ([`mining`](crate::mining)'s hits on such blocks have the world to
//! themselves), so whatever reaches it later that frame finds it empty and
//! spills. A block placed with contents holds them on
//! [`PlacedContents`] until its block entity is made, later that frame; if
//! it's gone by then, they drop as the item they were in.
//!
//! [`BlockEntityPart::taking`]: defaria_core::block_entity::BlockEntityPart::taking
//! [`Blocked::TooHeavy`]: defaria_core::mining::Blocked::TooHeavy

use std::{collections::BTreeMap, sync::Arc};

use bevy::{platform::collections::HashMap, prelude::*};

use crate::block_entity::{BlockEntities, BlockEntityParts};
use defaria_core::{
    block_entity::Taking,
    content::{BlockState, Content},
    inventory::{ItemStack, packed::Packed},
};

/// The items placed this frame with something in them, by the voxel they
/// were placed in, until
/// [`follow_block_changes`](crate::block_entity::follow_block_changes)
/// makes their block entities.
#[derive(Resource, Debug, Default)]
pub struct PlacedContents(pub HashMap<IVec3, ItemStack>);

/// What the block entity at `pos`, of a block of `state`, holds that goes
/// with it: `None` if there's nothing, or no block entity.
pub fn pack(world: &World, pos: IVec3, state: BlockState) -> Option<Arc<Packed>> {
    let content = world.resource::<Content>();
    let entity = world.get_resource::<BlockEntities>()?.get(pos)?;
    let entity = world.get_entity(entity).ok()?;
    let mut parts = BTreeMap::new();
    let mut worth_it = false;
    for part in world.resource::<BlockEntityParts>().iter() {
        let Some((taking, saved)) = (part.take)(entity, state, content) else {
            continue;
        };
        worth_it |= taking == Taking::Taken;
        parts.insert(part.key.to_owned(), saved);
    }
    worth_it.then(|| Arc::new(Packed::new(content, state, parts)))
}

/// Empties the block entity at `pos`, of a block of `state`, of what
/// [`pack`] took: each part is a new one again.
pub fn empty(world: &mut World, pos: IVec3, state: BlockState) {
    let Some(entity) = world.resource::<BlockEntities>().get(pos) else {
        return;
    };
    world.resource_scope(|world, content: Mut<Content>| {
        world.resource_scope(|world, parts: Mut<BlockEntityParts>| {
            let Ok(mut entity) = world.get_entity_mut(entity) else {
                return;
            };
            for part in parts.iter() {
                (part.empty)(&mut entity, state, &content);
            }
        });
    });
}

/// Which of `stacks`, what breaking a block of `state` gives, places the
/// same block.
pub fn own_item(content: &Content, state: BlockState, stacks: &[ItemStack]) -> Option<usize> {
    let block = content.state(state).block;
    stacks.iter().position(|stack| {
        let places = content.item_state(stack.item).and_then(|item| item.block);
        places.is_some_and(|places| content.state(places).block == block)
    })
}

/// Puts `packed` in the item among `stacks` (what breaking a block of
/// `state` gives) that places the same block. Returns whether there is one.
pub fn put_in(
    content: &Content,
    state: BlockState,
    packed: &Arc<Packed>,
    stacks: &mut Vec<ItemStack>,
) -> bool {
    let Some(index) = own_item(content, state, stacks) else {
        return false;
    };
    let mut one = ItemStack::one(stacks[index].item);
    one.data.packed = Some(packed.clone());
    // Any more of it are as they were.
    stacks[index].count -= 1;
    if stacks[index].count == 0 {
        stacks.remove(index);
    }
    stacks.push(one);
    true
}

#[cfg(test)]
mod tests;
