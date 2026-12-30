//! Items put down: a player lays what's in their hand on the ground, where
//! it stays until someone takes it up.
//!
//! - **Laying:** Shift and right click with an item that places no block
//!   ([`UseStep::Lay`]) puts it in a block the player's rules name
//!   (`lays`, [`Content::lays`]), where that block could be placed. The
//!   item is the very one in hand, with its wear, its fluid and its data;
//!   in creative too, or a new one if the player carries none. Where it
//!   can't lie, or Shift is the item's own there ([`keeps_shift`]: a
//!   wrench on a machine or a conduit, a fluid container on fluid, either
//!   that or a scripted item on a block that's used, and an item that
//!   `uses_shift` anywhere), the click goes on to the next step.
//!   What's laid waits in [`NewlyLaid`] until its block has a block entity,
//!   later that frame; nothing's mined there until it has. With Shift
//!   where one lies already, nothing happens.
//! - **Holding:** the block's block entity has a [`LaidItem`] part, saved
//!   with its chunk: one block for every item, so other mods' can be laid
//!   too. Clients are shown it as they are any entity
//!   ([`Kind::Laid`]), with the light it gives off in hand.
//! - **Taking up:** breaking the block gives who does the item back
//!   ([`mining`](crate::mining)), in creative too, or isn't done if they
//!   can't carry it. When the block goes any other way (what it lay on is
//!   broken, a script replaces it), the item's left there as a dropped one.

use std::f32::consts::FRAC_PI_2;

use bevy::{math::DVec3, platform::collections::HashMap, prelude::*};

use crate::{
    block_edit::{BlockEditSystems, DropRng, Placed},
    block_entity::{
        BlockEntities, BlockEntitySystems, NoteChanges, RegisterBlockEntityPart,
        follow_block_changes,
    },
    dropped_item::{DroppedItem, drop_item},
    script::{ScriptIndex, using::is_used},
};
use defaria_core::{
    block_edit::{fluid_target, placing_block_for},
    block_entity::{BlockEntityPart, Taking, Value},
    content::{BlockState, Content, Direction, ItemAction, ItemState},
    effect::{BlockEffect, BlockEffectKind},
    game_mode::{GameMode, harvest},
    hotbar::{ActiveSlot, Hotbar, held},
    inventory::{
        Inventory, ItemStack,
        saved::{load_stack, save_stack},
    },
    physics::Body,
    player::Look,
    replication::{HandLight, Kind, Replicated},
    use_action::{Use, UseAction, UseStep},
    world::{RemeshChunks, VoxelChanged, Voxels},
};

pub struct LaidItemPlugin;

impl Plugin for LaidItemPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NewlyLaid>()
            .init_resource::<DropRng>()
            .register_type::<LaidItem>()
            .register_block_entity_part::<LaidItem>()
            .add_systems(
                Update,
                (
                    lay_items
                        .in_set(UseStep::Lay)
                        .before(BlockEditSystems)
                        .before(RemeshChunks),
                    // While the block entity of one that's gone is there.
                    spill_laid
                        .in_set(BlockEntitySystems)
                        .before(follow_block_changes),
                    // Once the block entities made this frame are there.
                    fill_laid
                        .in_set(BlockEntitySystems)
                        .after(follow_block_changes)
                        .before(NoteChanges),
                    show_laid.after(BlockEntitySystems),
                ),
            );
    }
}

/// The item lying in a block with `laid_item`, and which way.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct LaidItem {
    /// One item. None in a block that something other than a player put
    /// there (the `fill` command).
    pub stack: Option<ItemStack>,
    /// How many quarter turns it's turned, counter-clockwise from above:
    /// at 0 its top is to the north, as it is laid facing north.
    pub turn: u8,
}

impl BlockEntityPart for LaidItem {
    const KEY: &'static str = "laid_item";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        content.is_laid_item(state).then(Self::default)
    }

    /// `stack`, as a machine's slot saves one, and `turn`.
    fn save(&self, content: &Content) -> Value {
        let stack = (self.stack.as_ref()).and_then(|stack| save_stack(content, stack));
        let parts = [("turn".to_owned(), Value::Int(self.turn.into()))]
            .into_iter()
            .chain(stack.map(|stack| ("stack".to_owned(), stack)));
        Value::Table(parts.collect())
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if version != Self::VERSION || !content.is_laid_item(state) {
            return None;
        }
        let parts = value.as_table()?;
        let turn = u8::try_from(parts.get("turn")?.as_int()?).ok()?;
        let stack = match parts.get("stack") {
            Some(saved) => load_stack(content, saved, "an item put down")?,
            None => None,
        };
        Some(Self {
            stack,
            turn: turn % 4,
        })
    }

    /// The item's given on its own (`mining`), never in a block's.
    fn taking(&self) -> Taking {
        Taking::Left
    }
}

/// Items laid this frame, by voxel, until their block entities are made.
#[derive(Resource, Debug, Default)]
pub(crate) struct NewlyLaid(HashMap<IVec3, LaidItem>);

impl NewlyLaid {
    /// Whether an item was laid at `pos` this frame, which its block doesn't
    /// hold yet.
    pub(crate) fn is_at(&self, pos: IVec3) -> bool {
        self.0.contains_key(&pos)
    }
}

/// The item lying in the voxel at `pos`, if one is.
pub(crate) fn lying_at(world: &World, pos: IVec3) -> Option<ItemStack> {
    let entity = world.get_resource::<BlockEntities>()?.get(pos)?;
    world.get::<LaidItem>(entity)?.stack.clone()
}

/// Empties the voxel at `pos` of the item lying there, which someone has
/// now.
pub(crate) fn take_from(world: &mut World, pos: IVec3) {
    let entity = world.resource::<BlockEntities>().get(pos);
    if let Some(mut laid) = entity.and_then(|entity| world.get_mut::<LaidItem>(entity)) {
        laid.stack = None;
    }
}

/// How many quarter turns something laid by someone looking the way `eyes`
/// do is turned, so its top is away from them.
fn turn_for(eyes: &defaria_core::player::EyePose) -> u8 {
    let quarters = (Look::from_rotation(eyes.rotation).yaw / FRAC_PI_2).round();
    quarters.rem_euclid(4.0) as u8
}

/// Whether Shift and right click with `item` does something of its own
/// where it's aimed: anything, if it says so (`uses_shift`); a wrench on
/// what has sides to set, or on a conduit; a fluid container on fluid or
/// beside it; and a container, or an item with a script, on a block that's
/// used without Shift, which is the only way to use them there.
fn keeps_shift(
    content: &Content,
    scripts: Option<&ScriptIndex>,
    voxels: &Voxels,
    using: &Use,
    state: ItemState,
) -> bool {
    let (Some(item), Some(hit)) = (content.item_of(state), using.target) else {
        return false;
    };
    let Some(on) = voxels.get(hit.block) else {
        return false;
    };
    if item.uses_shift {
        return true;
    }
    if item.action == Some(ItemAction::Wrench) {
        let machine = content.machine(on);
        return content.block_of(on).is_conduit()
            || machine.is_some_and(|machine| machine.side_kinds().next().is_some());
    }
    let holds_fluid = item.fluid_capacity.is_some();
    let scripted = scripts.is_some_and(|scripts| scripts.item_use(content, state).is_some());
    // One that's read takes no click from a container: it pours there.
    let read = scripted && content.clues_read.contains_key(&on);
    if read || (holds_fluid || scripted) && is_used(content, scripts, on) {
        return true;
    }
    // Fluid beside it is on its way in, as where a bucket's just been filled.
    let on_fluid = || {
        let aimed = fluid_target(&using.eyes, content, voxels).map(|hit| hit.block);
        let front = hit.block + hit.normal;
        let around = Direction::ALL.map(|side| front + side.normal());
        (aimed.into_iter().chain([front]).chain(around)).any(|pos| {
            voxels
                .get_with_fluid(pos)
                .is_some_and(|(_, fluid)| fluid.is_some())
        })
    };
    holds_fluid && on_fluid()
}

/// Lays the item in hand where it's aimed, for each use with Shift held, if
/// it's one that places no block, it can lie there and Shift isn't its own
/// there.
fn lay_items(
    mut players: Query<(
        Entity,
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        Option<&mut Inventory>,
        Option<&GameMode>,
    )>,
    content: Res<Content>,
    scripts: Option<Res<ScriptIndex>>,
    bodies: Query<&Body, Without<DroppedItem>>,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    mut newly: ResMut<NewlyLaid>,
    mut effects: MessageWriter<BlockEffect>,
    mut placed: MessageWriter<Placed>,
) {
    let Some(block) = content.lays() else {
        return;
    };
    for (player, mut action, hotbar, active, mut inventory, mode) in &mut players {
        let Some(using) = action.pending().filter(|using| using.sneak) else {
            continue;
        };
        let mode = mode.copied().unwrap_or_default();
        let Some(held) = held(hotbar, *active, inventory.as_deref(), mode) else {
            continue;
        };
        let lies = (content.item_state(held.item)).is_some_and(|item| item.block.is_none());
        if !lies || keeps_shift(&content, scripts.as_deref(), &voxels, &using, held.item) {
            continue;
        }
        let boxes = bodies.iter().map(Body::aabb);
        let Some(placing) = placing_block_for(&content, &voxels, &using, block, false, mode, boxes)
        else {
            // Another click where something's just been laid, aimed at it or
            // at the wall behind it, is no wish to pour the next bucket
            // over it.
            let there = |pos| (voxels.get(pos)).is_some_and(|on| content.is_laid_item(on));
            let hit = using.target;
            if hit.is_some_and(|hit| there(hit.block) || there(hit.block + hit.normal)) {
                action.claim();
            }
            continue;
        };
        // The very one in hand, or in creative one from nowhere.
        let carried = (inventory.as_deref())
            .and_then(|inventory| hotbar.held(*active, inventory))
            .map(|stack| ItemStack {
                count: 1,
                ..stack.clone()
            });
        let stack = match (carried, &mut inventory) {
            (Some(stack), Some(inventory)) => {
                if !inventory.remove_kind(&stack, 1) {
                    continue;
                }
                stack
            }
            _ => ItemStack::one(held.item),
        };
        action.claim();
        // A plant it's laid over, as when a block's placed over one.
        if let Some(inventory) = &mut inventory {
            let _lost = harvest(
                mode,
                inventory,
                &content,
                placing.replaced,
                None,
                &mut rng.0,
            );
        }
        voxels.set_block(placing.pos, placing.block);
        let turn = turn_for(&using.eyes);
        newly.0.insert(
            placing.pos,
            LaidItem {
                stack: Some(stack),
                turn,
            },
        );
        placed.write(Placed {
            player,
            pos: placing.pos,
            block: placing.added,
        });
        effects.write(BlockEffect {
            pos: placing.pos,
            state: placing.added,
            kind: BlockEffectKind::Placed,
        });
    }
}

/// Leaves `stack` lying in the voxel at `pos` as a dropped item.
fn drop_at(commands: &mut Commands, pos: IVec3, stack: ItemStack) {
    let at = pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    drop_item(commands, stack, at, DVec3::ZERO);
}

/// Drops the item lying in each block replaced by another, unless whoever
/// broke it has it.
fn spill_laid(
    mut changes: MessageReader<VoxelChanged>,
    content: Res<Content>,
    index: Res<BlockEntities>,
    mut laid: Query<&mut LaidItem>,
    mut commands: Commands,
) {
    for change in changes.read().filter(|change| !change.moved) {
        if content.state(change.before).block == content.state(change.after).block {
            continue;
        }
        let stack = (index.get(change.pos))
            .and_then(|entity| laid.get_mut(entity).ok())
            .and_then(|mut laid| laid.stack.take());
        if let Some(stack) = stack {
            drop_at(&mut commands, change.pos, stack);
        }
    }
}

/// Puts what was laid this frame in its block's block entity, or drops it
/// if the block's gone already. By now what has a block entity is what's
/// there at the end of the frame, whatever came and went during it.
fn fill_laid(
    mut newly: ResMut<NewlyLaid>,
    index: Res<BlockEntities>,
    mut blocks: Query<&mut LaidItem>,
    mut commands: Commands,
) {
    if newly.0.is_empty() {
        return;
    }
    for (pos, new) in newly.0.drain() {
        let block = index
            .get(pos)
            .and_then(|entity| blocks.get_mut(entity).ok());
        match (block, new.stack) {
            (Some(mut block), stack) if block.stack.is_none() => {
                *block = LaidItem {
                    stack,
                    turn: new.turn,
                };
            }
            (_, Some(stack)) => drop_at(&mut commands, pos, stack),
            _ => {}
        }
    }
}

/// Shows clients each item as it's laid or loaded, and no more once it's
/// taken.
fn show_laid(
    laid: Query<(Entity, &LaidItem), Changed<LaidItem>>,
    content: Res<Content>,
    mut commands: Commands,
) {
    for (entity, laid) in &laid {
        let mut entity = commands.entity(entity);
        let Some(stack) = &laid.stack else {
            entity.try_remove::<(Replicated, HandLight, Look)>();
            continue;
        };
        let light = content
            .item_of(stack.item)
            .and_then(|item| Some(HandLight::single(item.light?, item.extended_light)));
        entity.try_insert((
            Replicated(Kind::Laid(stack.item)),
            light.unwrap_or_default(),
            Look {
                yaw: f32::from(laid.turn) * FRAC_PI_2,
                pitch: 0.0,
            },
        ));
    }
}

#[cfg(test)]
mod tests;
