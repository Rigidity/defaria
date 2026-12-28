//! Dropped items: items lying in the world as entities of their own.
//!
//! A [`DroppedItem`] has a small [`Body`] that falls and comes to rest on
//! blocks, as the player's does. Stacks of the same kind close together
//! merge into one. A player picks one up by using it (right click on it,
//! the first step of a use, [`UseStep::PickUp`]), taking as much of it as
//! they can carry, or by walking near it, if their rules say so
//! ([`collect`]). One left lying for [`LIFETIME`] seconds of loaded time
//! is gone, unless it's a block taken up with something in it
//! ([`packed`](crate::packed)).
//!
//! The server owns them and shows them to clients as
//! [`Replicated`] entities of [`Kind::Item`], which they draw lying flat
//! (`defaria_client::replication`), and outline under the crosshair.
//!
//! They're saved with the chunk they're in (`SavedEntities`, written in
//! `BeforeChunkSave`), despawn when it unloads and come back when it
//! loads. Players throw them with [`ClientMessage::Drop`] (the drop key,
//! or dragging an item out of the inventory screen), the `drop` command
//! makes them for scenarios and mods' scripts with `world.drop`
//! ([`drop_item`]), and blocks that break on their own or by a script
//! leave their drops lying ([`drop_block`]).
//!
//! Breaking a block still puts it straight in the inventory (see
//! `docs/decisions.md`).

use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use crate::{
    block_entity::BlockEntityChanged,
    packed::{self, PlacedContents},
    server::Connection,
    stats::Dead,
    streaming::{BeforeChunkSave, ChunkUnloaded, ChunksSaving, SaveOnExit, SavedEntities},
};
use defaria_core::{
    block_edit::solid_target,
    block_entity::Value,
    content::{BlockState, Content, GameSound},
    dropped_item::{SIZE, targeted_item},
    effect::SoundAt,
    game_mode::{GameMode, give_all, rolled},
    inventory::{
        Inventory, ItemStack,
        saved::{load_stack, save_stack},
    },
    net::ClientMessage,
    physics::{Body, Shapes, WorldShapes, collides, is_loaded},
    player::{Eyes, Player},
    replication::{Kind, Replicated},
    use_action::{UseAction, UseStep},
    world::{Chunk, ChunkCoord, SavedEntity, Voxels},
};

/// The kind dropped items are saved as with their chunk.
pub const KIND: &str = "item";
/// How long one lies before it's gone, in seconds of loaded time.
pub const LIFETIME: f32 = 300.0;
/// How far apart (between their middles) two stacks of a kind can be and
/// merge.
pub const MERGE_DISTANCE: f64 = 1.0;
/// How fast one falls faster, in blocks a second each second, times the
/// planet's gravity.
const GRAVITY: f64 = 32.0;
/// The fastest one falls, in blocks a second.
const TERMINAL_SPEED: f64 = 60.0;
/// How quickly one sliding along the ground stops: the share of its
/// sideways speed kept each second.
const GROUND_FRICTION: f64 = 0.0005;
/// The share of its sideways speed one in the air keeps each second.
const AIR_DRAG: f64 = 0.67;
/// How fast a player throws one, in blocks a second, forward and up.
const THROW_SPEED: f64 = 6.0;
const THROW_LIFT: f64 = 2.0;

mod collect;

pub use collect::LeftBy;

pub struct DroppedItemPlugin;

impl Plugin for DroppedItemPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<DroppedItem>()
            .register_type::<LeftBy>()
            .add_message::<SoundAt>()
            .add_observer(spawn_saved_items)
            .add_systems(FixedUpdate, fall)
            .add_systems(
                Update,
                (
                    // Before the save, which takes the players too: an item
                    // thrown or collected is never in both or neither.
                    (
                        throw,
                        age,
                        merge,
                        // One used this frame is the use's, not theirs for
                        // being near it.
                        collect::collect.after(UseStep::PickUp),
                    )
                        .chain()
                        .before(BeforeChunkSave),
                    pick_up.in_set(UseStep::PickUp),
                    record_items.in_set(BeforeChunkSave),
                    despawn_unloaded.after(crate::streaming::UnloadChunks),
                ),
            )
            .add_systems(SaveOnExit, record_items.in_set(BeforeChunkSave));
    }
}

/// An item lying in the world. Its place is its [`Body`]'s.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
#[require(LeftBy)]
pub struct DroppedItem {
    pub stack: ItemStack,
    /// Seconds it's lain, loaded.
    pub age: f32,
}

/// Puts `stack` in the world as a dropped item, the middle of the bottom
/// of its box at `at`, moving at `velocity`.
pub fn drop_item(commands: &mut Commands, stack: ItemStack, at: DVec3, velocity: DVec3) -> Entity {
    commands
        .spawn(item_bundle(DroppedItem { stack, age: 0.0 }, at, velocity))
        .id()
}

/// Leaves what mining `state` with nothing in hand gives, rolled from `rng`,
/// lying in the voxel at `pos`, with what its block entity holds in it
/// ([`packed`](crate::packed)).
pub fn drop_block(
    commands: &mut Commands,
    content: &Content,
    pos: IVec3,
    state: BlockState,
    rng: &mut u64,
) {
    let mut stacks = rolled(content, state, None, rng);
    let drop_at = move |commands: &mut Commands, stacks: Vec<ItemStack>| {
        for stack in stacks {
            drop_item(commands, stack, pos.as_dvec3() + 0.5, DVec3::ZERO);
        }
    };
    if !content.block_of(state).has_block_entity() {
        drop_at(commands, stacks);
        return;
    }
    commands.queue(move |world: &mut World| {
        // One placed this frame with something in it drops as the item it
        // was (`follow_block_changes`), and gives no other.
        let placed = world.get_resource::<PlacedContents>();
        if placed.is_some_and(|placed| placed.0.contains_key(&pos)) {
            return;
        }
        take_up(world, pos, state, &mut stacks);
        drop_at(&mut world.commands(), stacks);
        world.flush();
    });
}

/// Takes what the block entity at `pos`, of a block of `state`, holds into
/// its own item among `stacks`, what breaking it gives, if there is one.
/// Returns whether anything was. For a queued command, once what's changing
/// the block has: the voxel's block entity outlasts the block until the end
/// of the frame.
fn take_up(world: &mut World, pos: IVec3, state: BlockState, stacks: &mut Vec<ItemStack>) -> bool {
    let taken = packed::pack(world, pos, state)
        .is_some_and(|packed| packed::put_in(world.resource::<Content>(), state, &packed, stacks));
    if taken {
        packed::empty(world, pos, state);
    }
    taken
}

/// What becomes of the block of `state` at `pos`, one with a block entity,
/// broken as what it rested on went, `stacks` being what it gives. With
/// something in it, it lies there with that in it, whatever its
/// `drops_unsupported`. Otherwise that's `miner`'s, who broke what it
/// rested on (nothing in creative), and what they don't take lies there if
/// it `drops_unsupported`.
pub fn drop_resting(
    commands: &mut Commands,
    content: &Content,
    pos: IVec3,
    state: BlockState,
    mut stacks: Vec<ItemStack>,
    miner: Option<(Entity, GameMode)>,
) {
    let drops = content.block_of(state).drops_unsupported;
    commands.queue(move |world: &mut World| {
        if !take_up(world, pos, state, &mut stacks) {
            if let Some((miner, mode)) = miner {
                if mode.is_creative() {
                    return;
                }
                stacks = world.resource_scope(|world, content: Mut<Content>| {
                    let inventory = world.get_mut::<Inventory>(miner);
                    match inventory {
                        Some(mut inventory) => give_all(&mut inventory, &content, stacks)
                            .err()
                            .unwrap_or_default(),
                        None => stacks,
                    }
                });
            }
            if !drops {
                return;
            }
        }
        let mut commands = world.commands();
        for stack in stacks {
            drop_item(&mut commands, stack, pos.as_dvec3() + 0.5, DVec3::ZERO);
        }
        world.flush();
    });
}

fn item_bundle(item: DroppedItem, at: DVec3, velocity: DVec3) -> impl Bundle {
    let mut body = Body::new(at, DVec3::splat(SIZE), 0.0);
    body.velocity = velocity;
    (
        Name::new("Dropped Item"),
        Replicated(Kind::Item(item.stack.item)),
        item,
        body,
        Transform::from_translation(at.as_vec3()),
    )
}

/// Each step, items fall, slide to a stop on the ground and come to rest
/// on what's under them. One inside a block (a block placed over it) comes
/// out of it ([`way_out`]).
fn fall(
    time: Res<Time>,
    content: Res<Content>,
    shapes: WorldShapes,
    mut items: Query<(&mut Body, &mut Transform), With<DroppedItem>>,
) {
    let dt = time.delta_secs_f64();
    if dt <= 0.0 {
        return;
    }
    let gravity = GRAVITY * content.gravity();
    for (mut body, mut transform) in &mut items {
        // (The unloaded world is solid, so this is so of one reaching into
        // it too.)
        if collides(body.aabb(), &shapes) {
            if let Some(out) = way_out(&body, &shapes) {
                body.teleport(out);
                transform.translation = body.position.as_vec3();
            }
            continue;
        }
        let mut velocity = body.velocity;
        velocity.y = (velocity.y - gravity * dt).max(-TERMINAL_SPEED);
        let keep = if body.on_ground {
            GROUND_FRICTION
        } else {
            AIR_DRAG
        };
        let keep = keep.powf(dt);
        velocity.x *= keep;
        velocity.z *= keep;
        body.advance(velocity * dt, velocity, &shapes);
        transform.translation = body.position.as_vec3();
    }
}

/// Where an item inside a block goes to be out of it: to the side, if
/// only its edge is in the block, the voxel its middle is in being open;
/// otherwise up a voxel, and again until it's out. `None`, to stay where
/// it is until more has loaded, if it reaches into a chunk that isn't
/// loaded, or would.
fn way_out(body: &Body, shapes: &impl Shapes) -> Option<DVec3> {
    let (at, aabb) = (body.position, body.aabb());
    if !is_loaded(aabb, shapes) {
        return None;
    }
    let within = |v: f64| v.clamp(v.floor() + SIZE / 2.0, v.floor() + 1.0 - SIZE / 2.0);
    let beside = DVec3::new(within(at.x), at.y, within(at.z));
    if !collides(aabb.offset(beside - at), shapes) {
        return Some(beside);
    }
    let up = DVec3::new(at.x, at.y.floor() + 1.0, at.z);
    is_loaded(aabb.offset(up - at), shapes).then_some(up)
}

/// Players throw what they ask to: from their inventory, or in creative
/// from nowhere if they have none of it.
fn throw(
    mut commands: Commands,
    content: Res<Content>,
    mut sounds: MessageWriter<SoundAt>,
    shapes: WorldShapes,
    mut players: Query<
        (Entity, &Connection, &mut Inventory, Option<&GameMode>, Eyes),
        (With<Player>, Without<Dead>),
    >,
) {
    let wait = (content.player_rules().pickup).map_or(0.0, |pickup| pickup.delay);
    for (player, connection, mut inventory, mode, eyes) in &mut players {
        for message in connection.inbox() {
            let ClientMessage::Drop(stack) = message else {
                continue;
            };
            if stack.count == 0 {
                continue;
            }
            let creative = mode.copied().unwrap_or_default().is_creative();
            // What's thrown is what they had, not what their client says it
            // is. (Looked for first: what isn't there changes nothing.)
            let stack = if inventory.count_kind(stack) > 0 {
                let Some(taken) = inventory.take(stack, stack.count) else {
                    continue;
                };
                taken
            } else if creative && content.item_state(stack.item).is_some() {
                ItemStack::new(stack.item, stack.count)
            } else {
                continue;
            };
            let eyes = eyes.transform();
            let forward = eyes.forward().as_dvec3();
            // From a little below the eyes, inside the player's own box
            // (which is clear), out in front as far as nothing's in the
            // way, so it can't start inside a wall and pass through it.
            let start = eyes.translation.as_dvec3() - DVec3::Y * (0.3 + SIZE / 2.0);
            let mut body = Body::new(start, DVec3::splat(SIZE), 0.0);
            body.advance(forward * 0.4, DVec3::ZERO, &shapes);
            let velocity = forward * THROW_SPEED + DVec3::Y * THROW_LIFT;
            let item = drop_item(&mut commands, stack, body.position, velocity);
            commands.entity(item).insert(LeftBy::thrower(player, wait));
            let at = body.position.as_vec3();
            sounds.write_batch(SoundAt::game(&content, GameSound::Drop, at));
        }
    }
}

/// Items age, and go once they've lain long enough, but for one with
/// something packed in it: a crate of a player's things.
fn age(time: Res<Time>, mut commands: Commands, mut items: Query<(Entity, &mut DroppedItem)>) {
    let dt = time.delta_secs();
    for (entity, mut item) in &mut items {
        item.age += dt;
        if item.age >= LIFETIME && !item.stack.is_loaded() {
            commands.entity(entity).despawn();
        }
    }
}

/// Stacks of a kind close together become one: the bigger takes the
/// smaller (the older of two the same size), keeping the younger age, so
/// merging doesn't hurry either away, and left by whoever left either.
/// Unique items stay apart.
fn merge(
    content: Res<Content>,
    mut commands: Commands,
    mut items: Query<(Entity, &Body, &mut DroppedItem, &mut LeftBy)>,
) {
    let mut gone: HashSet<Entity> = HashSet::new();
    let all: Vec<(Entity, DVec3, ItemStack)> = items
        .iter()
        // (One just picked up has none left, and is about to go.)
        .filter(|(_, _, item, _)| item.stack.count > 0 && !item.stack.is_alone(&content))
        .map(|(entity, body, item, _)| (entity, body.position, item.stack.clone()))
        .collect();
    for (i, (a, at_a, stack_a)) in all.iter().enumerate() {
        for (b, at_b, stack_b) in &all[i + 1..] {
            if gone.contains(a) || gone.contains(b) || !stack_a.same_kind(stack_b) {
                continue;
            }
            if at_a.distance(*at_b) > MERGE_DISTANCE {
                continue;
            }
            let [Ok(first), Ok(second)] = [items.get(*a), items.get(*b)] else {
                continue;
            };
            let (first, second) = (first.2.clone(), second.2.clone());
            let Some(count) = first.stack.count.checked_add(second.stack.count) else {
                continue;
            };
            let a_keeps = (first.stack.count, first.age) >= (second.stack.count, second.age);
            let (keep, lose) = if a_keeps { (*a, *b) } else { (*b, *a) };
            let Ok([(_, _, mut kept, mut kept_left), (_, _, mut lost, lost_left)]) =
                items.get_many_mut([keep, lose])
            else {
                continue;
            };
            kept.stack.count = count;
            kept.age = first.age.min(second.age);
            kept_left.also(&lost_left);
            // Not saved again before it's gone (as one picked up isn't).
            lost.stack.count = 0;
            gone.insert(lose);
            commands.entity(lose).despawn();
        }
    }
}

/// A player using the item under its crosshair (in front of any block)
/// takes as much of it as it can carry, and the use is the pickup's:
/// even when none fits, so it doesn't place a block over the item, and
/// when the item the client saw is gone (they'd just collected it). The
/// use aims from where the client says the eyes were; the item must be
/// in reach of where the server has them too.
fn pick_up(
    content: Res<Content>,
    mut commands: Commands,
    mut sounds: MessageWriter<SoundAt>,
    mut players: Query<
        (&mut UseAction, &mut Inventory, Eyes),
        (With<Player>, Without<Dead>, Without<DroppedItem>),
    >,
    mut items: Query<(Entity, &Body, &mut DroppedItem)>,
    voxels: Voxels,
) {
    for (mut action, mut inventory, eyes) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let solid = solid_target(&using.eyes, &content, &voxels);
        let lying = items
            .iter()
            .filter(|(_, _, item)| item.stack.count > 0)
            .map(|(entity, body, _)| (entity, body.position));
        let target = targeted_item(&content, &using.eyes, solid.as_ref(), lying);
        if target.is_some() || using.on_item {
            action.claim();
        }
        let Some(target) = target else {
            continue;
        };
        let Ok((entity, body, mut item)) = items.get_mut(target) else {
            continue;
        };
        let reach = f64::from(content.player_rules().reach) + 1.0;
        if eyes
            .transform()
            .translation
            .as_dvec3()
            .distance(body.position)
            > reach
        {
            continue;
        }
        let at = body.position;
        take(&content, &mut inventory, &mut item, at, &mut sounds);
        if item.stack.count == 0 {
            commands.entity(entity).despawn();
        }
    }
}

/// Moves as much of an item lying `at` as fits into a player's inventory,
/// which isn't marked changed if none does. An item with none left is to
/// be despawned: until it is, its count of 0 keeps it from being taken,
/// merged or saved again.
fn take(
    content: &Content,
    inventory: &mut Mut<Inventory>,
    item: &mut DroppedItem,
    at: DVec3,
    sounds: &mut MessageWriter<SoundAt>,
) {
    if inventory.room_for(content, &item.stack) == 0 {
        return;
    }
    let left = inventory.add(content, item.stack.clone());
    item.stack.count = left.map_or(0, |left| left.count);
    sounds.write_batch(SoundAt::game(content, GameSound::Pickup, at.as_vec3()));
}

/// Writes each chunk being saved's items into its [`SavedEntities`], and
/// notes the chunks whose items changed since, so they're saved.
fn record_items(
    saving: Res<ChunksSaving>,
    content: Res<Content>,
    items: Query<(&Body, &DroppedItem)>,
    mut chunks: Query<(&ChunkCoord, &mut SavedEntities)>,
    mut changed: MessageWriter<BlockEntityChanged>,
) {
    if saving.unloading.is_empty() && !saving.loaded {
        return;
    }
    let mut by_chunk: HashMap<IVec3, Vec<SavedEntity>> = HashMap::new();
    for (body, item) in &items {
        if item.stack.count == 0 {
            continue;
        }
        let Some(data) = save(&content, body.position, item) else {
            continue;
        };
        let chunk = ChunkCoord::split(body.position.floor().as_ivec3()).0.0;
        by_chunk.entry(chunk).or_default().push(SavedEntity {
            kind: KIND.into(),
            data,
        });
    }
    let unloading: HashSet<IVec3> = saving.unloading.iter().copied().collect();
    for (coord, mut saved) in &mut chunks {
        if !saving.loaded && !unloading.contains(&coord.0) {
            continue;
        }
        let ours = by_chunk.remove(&coord.0).unwrap_or_default();
        let theirs = saved.0.iter().filter(|entity| entity.kind != KIND);
        let mut now: Vec<SavedEntity> = theirs.cloned().chain(ours).collect();
        // By kind, so the other kinds' writers leave it as it is.
        now.sort_by(|a, b| a.kind.cmp(&b.kind));
        if saved.0 != now {
            saved.0 = now;
            changed.write(BlockEntityChanged { pos: coord.0 * 16 });
        }
    }
}

/// An item's saved form: its stack's ([`save_stack`]), with where it is
/// and how old.
fn save(content: &Content, at: DVec3, item: &DroppedItem) -> Option<Value> {
    let Some(Value::Table(mut table)) = save_stack(content, &item.stack) else {
        return None;
    };
    let pos = [at.x, at.y, at.z].map(Value::Float).to_vec();
    table.insert("pos".into(), Value::List(pos));
    table.insert("age".into(), Value::Float(item.age.into()));
    Some(Value::Table(table))
}

/// An item from its saved form, and where it is; `None` (with a warning)
/// for one that can't be read.
fn load(content: &Content, data: &Value) -> Option<(DroppedItem, DVec3)> {
    let Value::Table(table) = data else {
        warn!("dropped a saved item that isn't a table");
        return None;
    };
    let float = |value: &Value| match value {
        Value::Float(x) => Some(*x),
        Value::Int(x) => Some(*x as f64),
        _ => None,
    };
    let pos = match table.get("pos") {
        Some(Value::List(pos)) if pos.len() == 3 => {
            let xyz: Option<Vec<f64>> = pos.iter().map(float).collect();
            xyz.map(|xyz| DVec3::new(xyz[0], xyz[1], xyz[2]))
        }
        _ => None,
    }
    .filter(|pos| pos.is_finite());
    let stack = load_stack(content, data, "a dropped item");
    let (Some(pos), Some(stack)) = (pos, stack) else {
        warn!("dropped a saved item that's missing where it is, what it is or how many");
        return None;
    };
    let Some(stack) = stack else {
        warn!("dropped a saved item there are none of");
        return None;
    };
    let age = table.get("age").and_then(float).unwrap_or(0.0) as f32;
    let age = if age.is_finite() { age.max(0.0) } else { 0.0 };
    Some((DroppedItem { stack, age }, pos))
}

/// Spawns the items a chunk was loaded with, as it spawns, and keeps the
/// rest of what it saved (other kinds) to save again.
fn spawn_saved_items(
    add: On<Add<Chunk>>,
    mut chunks: Query<&mut Chunk>,
    content: Res<Content>,
    mut commands: Commands,
) {
    let Ok(mut chunk) = chunks.get_mut(add.entity) else {
        return;
    };
    let saved = chunk.bypass_change_detection().take_entities();
    let mut kept = Vec::new();
    for entity in saved {
        if entity.kind != KIND {
            kept.push(entity);
            continue;
        }
        if let Some((item, at)) = load(&content, &entity.data) {
            kept.push(entity);
            commands.spawn(item_bundle(item, at, DVec3::ZERO));
        }
    }
    commands.entity(add.entity).insert(SavedEntities(kept));
}

/// Items in chunks that unloaded go with them (saved first).
fn despawn_unloaded(
    mut unloaded: MessageReader<ChunkUnloaded>,
    mut commands: Commands,
    items: Query<(Entity, &Body), With<DroppedItem>>,
) {
    let gone: HashSet<IVec3> = unloaded.read().map(|unloaded| unloaded.0.0).collect();
    if gone.is_empty() {
        return;
    }
    for (entity, body) in &items {
        let chunk = ChunkCoord::split(body.position.floor().as_ivec3()).0.0;
        if gone.contains(&chunk) {
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests;
