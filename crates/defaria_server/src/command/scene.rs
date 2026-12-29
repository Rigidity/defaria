//! The commands that set up a scene: `fill`, `pour`, `put`, `hotbar`,
//! `give`, `drop` and `tp`. Each is a system run with its arguments, failing
//! with what was wrong.

use bevy::prelude::*;

use super::super::block_entity::BlockEntities;
use defaria_core::{
    content::{
        BlockState, COMBINED, Content, FULL_FLUID, ItemState, PART_SEPARATOR, Property, StateName,
        property_values, shaped_id, shaped_parts, str_pairs,
    },
    fluid_container,
    hotbar::{ActiveSlot, Hotbar},
    inventory::{Inventory, ItemStack},
    machine::{Slots, Tanks},
    player::{EYE_HEIGHT, Player, feet_below},
    world::{VoxelBlock, VoxelFluid, Voxels},
};

/// The state name `name` (see [`StateName`]). An id with no mod is the
/// first mod's, in load order, for which `exists` says there's one of that
/// name, so `stone` is the base game's (or the test mods') stone.
fn split_name(
    content: &Content,
    name: &str,
    exists: impl Fn(&str) -> bool,
) -> Result<StateName, String> {
    let mut parsed = StateName::parse(name)?;
    if let Some(id) = ids(content, &parsed.id).into_iter().find(|id| exists(id)) {
        parsed.id = id;
    }
    Ok(parsed)
}

/// The ids `id` may mean, in the order they're tried: itself if it names
/// its mod, or else the same name in each mod, in load order. A block a
/// shape made (`slab(stone)`) may leave out the mod of either, or both.
fn ids(content: &Content, id: &str) -> Vec<String> {
    if let Some((shape, block)) = shaped_parts(id) {
        let blocks = ids(content, block);
        return ids(content, shape)
            .iter()
            .flat_map(|shape| blocks.iter().map(move |block| shaped_id(shape, block)))
            .collect();
    }
    if id.contains(':') {
        return vec![id.to_owned()];
    }
    content
        .mods
        .iter()
        .map(|m| format!("{}:{id}", m.id))
        .collect()
}

/// The item state `name` means, named as for [`fill_state`].
pub fn item_state(content: &Content, name: &str) -> Result<ItemState, String> {
    let parsed = split_name(content, name, |id| content.item(id).is_some())?;
    let id = &parsed.id;
    let item = content.item(id).ok_or_else(|| format!("no item `{id}`"))?;
    let values = values(&parsed, &item.properties)?;
    item.state(&str_pairs(&values))
        .ok_or_else(|| format!("item `{id}` has no state `{name}`"))
}

/// `parsed`'s property values, checked against `properties`, a material
/// with no mod taken to be the block's or item's own mod's
/// (`soil[soil=dirt]`). An error names what's wrong after its id.
fn values(parsed: &StateName, properties: &[Property]) -> Result<Vec<(String, String)>, String> {
    let namespace = parsed
        .id
        .split_once(':')
        .map_or("", |(namespace, _)| namespace);
    let values = parsed.values.iter().map(|(k, v)| (k, v));
    property_values(properties, values, namespace)
        .map_err(|error| format!("`{}` {error}", parsed.id))
}

/// The block `name` means: a state, as [`fill_state`] reads it, or two
/// halves joined by a `+`, for the voxel of both
/// (`slab(stone)[half=bottom]+slab(planks)[half=top]`).
pub fn fill_block(content: &Content, name: &str) -> Result<VoxelBlock, String> {
    let Some((low, high)) = name.split_once(PART_SEPARATOR) else {
        return fill_state(content, name).map(VoxelBlock::One);
    };
    let (low, high) = (fill_state(content, low)?, fill_state(content, high)?);
    content
        .combine(low, high)
        .ok_or_else(|| format!("`{name}`: those two halves don't fit in one voxel"))
}

/// The state `name` means: a block id (with no mod, the first mod's that
/// has one so named), with `[property=value,…]` setting some of its
/// properties (a material with no mod being the block's mod's).
pub fn fill_state(content: &Content, name: &str) -> Result<BlockState, String> {
    let parsed = split_name(content, name, |id| content.block(id).is_some())?;
    let id = &parsed.id;
    let block = content
        .block(id)
        .ok_or_else(|| format!("no block `{id}`"))?;
    if id == COMBINED {
        return Err(format!(
            "`{COMBINED}` is two halves: name them, joined by a `{PART_SEPARATOR}`"
        ));
    }
    let values = values(&parsed, &block.properties)?;
    block
        .state(&str_pairs(&values))
        .ok_or_else(|| format!("block `{id}` has no state `{name}`"))
}

pub use super::parse::{MAX_BOX, box_volume};

/// Sets every voxel between `min` and `max` to `id`. Returns how many it
/// changed (not ones already as it leaves them, nor ones in chunks that
/// aren't loaded), and how many of the blocks it put need something to
/// rest on and have nothing ([`crate::support::unsupported`]): a wire
/// filled into the air, which breaks as soon as support is next checked,
/// after the commands, unless a later `fill` gives it something to rest
/// on.
pub(super) fn fill(
    In((min, max, id)): In<(IVec3, IVec3, String)>,
    content: Res<Content>,
    mut voxels: Voxels,
) -> Result<(usize, usize), String> {
    if box_volume(min, max) > MAX_BOX {
        return Err(format!("fill: that's more than {MAX_BOX} voxels"));
    }
    let block = if id == defaria_core::content::AIR {
        VoxelBlock::One(BlockState::AIR)
    } else {
        fill_block(&content, &id).map_err(|error| format!("fill: {error}"))?
    };
    let mut set = 0;
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let pos = IVec3::new(x, y, z);
                let now =
                    |voxels: &Voxels| Some((voxels.block(pos)?, voxels.get_with_fluid(pos)?.1));
                let before = now(&voxels);
                voxels.set_block(pos, block);
                // Air clears fluid too.
                if block.is_air() {
                    voxels.set_fluid(pos, None);
                }
                if before.is_some() && now(&voxels) != before {
                    set += 1;
                }
            }
        }
    }
    // Once the whole box is set, since what one rests on may be set after
    // it.
    let unsupported = match block {
        VoxelBlock::One(state) if content.support_side(state).is_some() => (min.x..=max.x)
            .flat_map(|x| {
                (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| (x, y, z)))
            })
            .map(IVec3::from)
            .filter(|&pos| {
                voxels.get(pos) == Some(state)
                    && crate::support::unsupported(&content, &voxels, pos).is_some()
            })
            .count(),
        _ => 0,
    };
    Ok((set, unsupported))
}

/// Puts `amount` blocks of the fluid `id` in the voxel at `pos`.
pub(super) fn pour(
    In((pos, id, amount)): In<(IVec3, String, f32)>,
    content: Res<Content>,
    mut voxels: Voxels,
) -> Result<(), String> {
    let state = fill_state(&content, &id).map_err(|error| format!("pour: {error}"))?;
    if !content.state(state).is_fluid() {
        return Err(format!("pour: `{id}` isn't a fluid"));
    }
    let units = (amount * FULL_FLUID as f32).round();
    if !(1.0..=FULL_FLUID as f32).contains(&units) {
        return Err(format!(
            "pour: {amount} blocks is out of range; it must be over 0 and at most 1"
        ));
    }
    // Filling it first makes room in a block that leaves none, and
    // replaces any other fluid; then it holds as much as was asked, up to
    // the room its block leaves.
    voxels.set(pos, state);
    let room = voxels.fluid_amount(pos);
    voxels.set_fluid(pos, VoxelFluid::of(state, (units as u16).min(room)));
    Ok(())
}

/// Puts `amount` of `what` in the machine at `pos`: items in its slot
/// group `name`, or blocks of fluid in its tank `name`.
pub(super) fn put(
    In((pos, name, amount, what)): In<(IVec3, String, f32, String)>,
    content: Res<Content>,
    index: Res<BlockEntities>,
    mut machines: Query<(Option<&mut Slots>, Option<&mut Tanks>)>,
) -> Result<(), String> {
    let at = |error: String| format!("put at {} {} {}: {error}", pos.x, pos.y, pos.z);
    let (slots, tanks) = index
        .get(pos)
        .and_then(|entity| machines.get_mut(entity).ok())
        .ok_or_else(|| at("there's no machine here".into()))?;
    // A fluid goes in a tank, anything else in a slot group: a machine
    // may have both by one name (a generator's `fuel`).
    let fluid = fill_state(&content, &what)
        .ok()
        .filter(|&state| content.state(state).is_fluid());
    if let (Some(fluid), Some(tank)) = (
        fluid,
        tanks
            .map(|tanks| tanks.into_inner())
            .and_then(|tanks| tanks.get_mut(&name)),
    ) {
        let id = content.block_of(fluid).id.clone();
        let units = (amount * FULL_FLUID as f32).round();
        if units < 1.0 {
            return Err(at(format!("{amount} blocks is too little")));
        }
        let units = units as u64;
        if !tank.takes(&id) || tank.room() < units {
            return Err(at(format!(
                "{amount} blocks of `{id}` don't fit in `{name}`"
            )));
        }
        tank.fill(&id, units);
        return Ok(());
    }
    if let Some(group) = slots
        .map(|slots| slots.into_inner())
        .and_then(|slots| slots.group_mut(&name))
    {
        let item = item_state(&content, &what).map_err(at)?;
        if amount < 1.0 || amount.fract() != 0.0 {
            return Err(at(format!("{amount} isn't a whole number of items")));
        }
        let stack = ItemStack::new(item, amount as u32);
        let room = group.room_for(&content, &stack);
        if room < stack.count {
            return Err(at(format!("only {room} of `{what}` fit in `{name}`")));
        }
        group.insert(&content, stack);
        return Ok(());
    }
    Err(at(format!(
        "the machine has no slot group, or tank for `{what}`, called `{name}`"
    )))
}

/// Puts the item `name` in `player`'s hotbar slot `slot` and makes it the
/// one in hand.
pub(super) fn hold_item(
    In((player, slot, name)): In<(Entity, usize, String)>,
    content: Res<Content>,
    mut players: Query<(&mut Hotbar, &mut ActiveSlot)>,
) -> Result<(), String> {
    // `none` empties the slot.
    let item = match name.as_str() {
        "none" => None,
        _ => Some(item_state(&content, &name).map_err(|error| format!("hotbar: {error}"))?),
    };
    let (mut hotbar, mut active) = players
        .get_mut(player)
        .map_err(|_| "hotbar: there's no player".to_string())?;
    hotbar.assign(slot, item);
    *active = ActiveSlot(slot);
    Ok(())
}

/// Puts `count` of the item `name` in `player`'s inventory, each holding
/// `fluid` if it's given. Returns how many didn't fit.
pub(super) fn give_items(
    In((player, name, count, fluid)): In<(Entity, String, u32, Option<(String, f32)>)>,
    content: Res<Content>,
    mut players: Query<&mut Inventory>,
) -> Result<u32, String> {
    let item = item_state(&content, &name).map_err(|error| format!("give: {error}"))?;
    let data = match fluid {
        Some((fluid, amount)) => {
            let state = fill_state(&content, &fluid).map_err(|error| format!("give: {error}"))?;
            let id = &content.block_of(state).id;
            let units = (amount * FULL_FLUID as f32).round().max(0.0) as u64;
            fluid_container::saved_data(&content, item, id, units)
                .map_err(|error| format!("give: `{name}` can't hold that: {error}"))?
        }
        None => default(),
    };
    let mut inventory = players
        .get_mut(player)
        .map_err(|_| "give: there's no player".to_string())?;
    Ok(inventory
        .add(&content, ItemStack { item, data, count })
        .map_or(0, |left| left.count))
}

/// The most voxels on a side of a box `structure` saves.
pub const MAX_STRUCTURE: i32 = defaria_core::content::structure::MAX_SIZE;

/// Saves the box from `min` to `max` (both included) as structure `name`
/// of mod `mod_id`: `structures/<name>.json5` in its folder, for a
/// `structure` feature to place. Says where it went.
pub(super) fn save_structure(
    In((min, max, mod_id, name)): In<(IVec3, IVec3, String, String)>,
    content: Res<Content>,
    voxels: Voxels,
    map: Res<defaria_core::world::ChunkMap>,
    saver: crate::block_entity::ChunkSaver,
) -> Result<String, String> {
    let size = max - min + IVec3::ONE;
    if size.max_element() > MAX_STRUCTURE {
        return Err(format!(
            "structure: at most {MAX_STRUCTURE} blocks on a side"
        ));
    }
    defaria_core::content::check_name(&name).map_err(|error| format!("structure: {error}"))?;
    let info = (content.mods.iter())
        .find(|info| info.id == mod_id)
        .ok_or_else(|| format!("structure: no mod `{mod_id}`"))?;
    if info.dir.starts_with("received/") {
        return Err(format!(
            "structure: `{mod_id}` came from a server; save into a mod of this one's"
        ));
    }
    // Each chunk the box touches, with its block entities written back.
    let mut chunks = std::collections::HashMap::new();
    for pos in [min, max] {
        if voxels.get(pos).is_none() {
            return Err(format!("structure: {pos} isn't loaded"));
        }
    }
    let mut saved = |pos: IVec3| {
        let (coord, local) = defaria_core::world::ChunkCoord::split(pos);
        let chunk = chunks
            .entry(coord)
            .or_insert_with(|| map.get(coord).and_then(|entity| saver.chunk(entity)));
        chunk
            .as_ref()
            .map(|chunk| (chunk.at(local), chunk.block_entity_at(local).cloned()))
    };
    let mut states = Vec::new();
    let mut entities = std::collections::HashMap::new();
    for y in 0..size.y {
        for z in 0..size.z {
            for x in 0..size.x {
                let pos = IVec3::new(x, y, z);
                let (state, entity) = saved(min + pos)
                    .ok_or_else(|| format!("structure: {} isn't loaded", min + pos))?;
                if content.is_combined(state) {
                    return Err(format!(
                        "structure: {} holds two halves, which structures can't keep yet",
                        min + pos
                    ));
                }
                states.push(state);
                if let Some(entity) = entity {
                    entities.insert(pos, entity);
                }
            }
        }
    }
    let index = |pos: IVec3| ((pos.y * size.z + pos.z) * size.x + pos.x) as usize;
    let text = defaria_core::content::structure::write_structure(
        &content,
        size,
        |pos| states[index(pos)],
        |pos| entities.get(&pos).cloned(),
    )
    .map_err(|error| format!("structure: {error}"))?;
    let folder = defaria_core::content::assets_dir()
        .join(&info.dir)
        .join("structures");
    let path = folder.join(format!("{name}.json5"));
    std::fs::create_dir_all(path.parent().unwrap_or(&folder))
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|error| format!("structure: can't write {}: {error}", path.display()))?;
    Ok(path.display().to_string())
}

/// Puts `count` of an item in the world as a dropped item at `at` (the
/// middle of the bottom of its box), to be picked up at once.
pub(super) fn drop_items(
    In((at, name, count)): In<(bevy::math::DVec3, String, u32)>,
    content: Res<Content>,
    mut commands: Commands,
) -> Result<(), String> {
    let item = item_state(&content, &name).map_err(|error| format!("drop: {error}"))?;
    // Each copy of a unique item lies on its own.
    let stacks = if defaria_core::inventory::model::is_unique(&content, item) {
        if count > 256 {
            return Err(format!("drop: at most 256 of unique `{name}` at once"));
        }
        vec![ItemStack::one(item); count as usize]
    } else {
        vec![ItemStack::new(item, count)]
    };
    for stack in stacks {
        crate::dropped_item::drop_item(&mut commands, stack, at, default());
    }
    Ok(())
}

/// Puts `player`'s eyes at `eyes`, standing (and flying, so it stays
/// there). Its client learns it from the next move it's told of.
pub(super) fn teleport(
    world: &mut World,
    player: Entity,
    eyes: bevy::math::DVec3,
) -> Result<(), String> {
    let mut entity = world
        .get_entity_mut(player)
        .ok()
        .filter(|entity| entity.contains::<Player>())
        .ok_or("tp: there's no player")?;
    let feet = feet_below(eyes, EYE_HEIGHT);
    crate::spawn::put_player(&mut entity, feet, true, None);
    Ok(())
}
