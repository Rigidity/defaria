//! Gravestones: what dying in survival costs. A player who dies leaves a
//! gravestone where they died, holding everything they carried, and
//! anyone can take it back.
//!
//! - **Dying:** a survival player who dies ([`PlayerDied`]) gets back
//!   what their crafting queue took, then everything in their
//!   [`Inventory`] (fluid containers' fluid and unique items' data with
//!   it), and what they wear, goes into a gravestone: the block the planet's `grave` names
//!   ([`Content::grave`]), put on the ground nearest where they died
//!   ([`grave_spot`]). Creative players keep everything, as does anyone
//!   on a planet that names none, or who carried nothing.
//! - **Holding:** the gravestone's block entity has a [`GraveItems`]
//!   part, saved with its chunk. A gravestone is made of nothing (its
//!   item, if its mod gives it one, places an empty one, which goes the
//!   first time it's used).
//! - **Taking back:** using it (right click, without Shift) puts as much
//!   of what it holds in the user's inventory as their weight limit lets
//!   in, anyone's, and the rest stays. Its owner first has on again what
//!   they wore, where nothing else is now, so a pack's there to carry the
//!   rest in; anyone else gets it with the other items. Once it's empty,
//!   it's gone.
//!   It can't be mined (a `grave` is `mineable: false`), which would lose
//!   what it holds.
//! - **Finding it:** the planet remembers whose each is ([`owners`]), and
//!   the player's client marks theirs on the map and in the world until
//!   it's gone.

pub mod owners;

use bevy::{platform::collections::HashMap, prelude::*};

use crate::{
    block_entity::{BlockEntities, BlockEntitySystems, RegisterBlockEntityPart},
    crafting::{CraftingQueue, give_back},
    server::Connection,
    stats::{Dead, PlayerDied, StatSystems},
    streaming::{BeforeChunkSave, SaveOnExit},
};
use defaria_core::{
    block_entity::{BlockEntityPart, Taking, Value},
    chat::{ChatKind, ChatLine},
    content::{BlockState, Content, FULL_FLUID, with_article},
    game_mode::GameMode,
    identity::PlayerId,
    inventory::{
        Inventory,
        saved::{load_stack, save_stack},
    },
    net::ServerMessage,
    physics::Body,
    save::WorldFiles,
    use_action::{UseAction, UseStep},
    world::Voxels,
    worn::{self, Worn, max_weight},
};
use owners::Graves;

/// How far above where a player died a gravestone looks for room, if
/// they died inside blocks.
pub const MAX_RISE: i32 = 8;
/// How far up out of a fluid that hurts (lava) a gravestone looks for
/// its top, in blocks.
pub const MAX_SURFACE: i32 = 64;

pub struct GravePlugin;

impl Plugin for GravePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NewGraves>()
            .init_resource::<Graves>()
            .init_resource::<WorldFiles>()
            .register_type::<GraveItems>()
            .register_block_entity_part::<GraveItems>()
            .add_observer(fill_grave)
            .add_observer(owners::forget_emptied)
            .add_observer(owners::check_remembered)
            // After the world has opened (its folder is known).
            .add_systems(PostStartup, owners::open_graves)
            .add_systems(
                Update,
                (
                    // As players die, and before block entities follow
                    // this frame's blocks, so the gravestone's is made
                    // (and filled) this frame.
                    make_graves.after(StatSystems).before(BlockEntitySystems),
                    take_from_graves.in_set(UseStep::Screen),
                    // An emptied one's goes with its block entity.
                    owners::send_graves.after(BlockEntitySystems),
                    owners::save_graves.after(BeforeChunkSave),
                ),
            )
            .add_systems(SaveOnExit, owners::save_graves.after(BeforeChunkSave));
    }
}

/// What a gravestone holds: everything a player carried when they died,
/// less what's been taken back.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct GraveItems {
    pub carried: Inventory,
    /// What they wore, by the slot it was in.
    pub worn: Worn,
}

impl GraveItems {
    fn is_empty(&self) -> bool {
        self.carried.is_empty() && self.worn.0.is_empty()
    }
}

impl BlockEntityPart for GraveItems {
    const KEY: &'static str = "grave";
    /// 2 added what they wore.
    const VERSION: u32 = 2;

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        content.is_grave(state).then(Self::default)
    }

    /// `carried`, a list of its stacks, each as machines' slots save
    /// theirs, and `worn`, one of those by slot.
    fn save(&self, content: &Content) -> Value {
        let carried = self.carried.entries().iter();
        let carried = carried.filter_map(|stack| save_stack(content, stack));
        let worn = self.worn.0.iter();
        let worn =
            worn.filter_map(|(slot, stack)| Some((slot.clone(), save_stack(content, stack)?)));
        let parts = [
            ("carried".to_owned(), Value::List(carried.collect())),
            ("worn".to_owned(), Value::Table(worn.collect())),
        ];
        Value::Table(parts.into())
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if !content.is_grave(state) {
            return None;
        }
        let parts = match version {
            1 => None,
            Self::VERSION => Some(value.as_table()?),
            _ => return None,
        };
        // All there was in version 1.
        let carried = parts.map_or(Some(value), |parts| parts.get("carried"));
        let Some(Value::List(saved)) = carried else {
            return None;
        };
        let mut items = Self::default();
        for saved in saved {
            if let Some(stack) = load_stack(content, saved, "a gravestone")? {
                items.carried.add(content, stack);
            }
        }
        if let Some(parts) = parts {
            for (slot, saved) in parts.get("worn")?.as_table()? {
                if let Some(stack) = load_stack(content, saved, "a gravestone")? {
                    items.worn.0.insert(slot.clone(), stack);
                }
            }
        }
        Some(items)
    }

    /// A gravestone goes once it's emptied.
    fn taking(&self) -> Taking {
        Taking::Left
    }
}

/// Gravestones put this frame, by voxel, with what they're to hold, until
/// their block entities are made.
#[derive(Resource, Debug, Default)]
pub struct NewGraves(HashMap<IVec3, GraveItems>);

/// Where a gravestone goes for a player who died with their feet in the
/// voxel `feet`: the free voxel (one a block placed there replaces: air,
/// fluid or a plant) on the ground below it, sinking through air and
/// fluid; or, with no ground above the bottom of the loaded world (a
/// fall into the void), `feet` itself. Died inside blocks, the first
/// free voxel above, up to [`MAX_RISE`]. A fluid that hurts (with a
/// `contact`: lava) counts as ground, so it floats on its top where it
/// can be reached, rising out of it, up to [`MAX_SURFACE`]. `None` if
/// there's no free voxel to be found.
pub fn grave_spot(content: &Content, voxels: &Voxels, feet: IVec3) -> Option<IVec3> {
    // Not where something no loaded mod defines is kept, which the
    // gravestone would take the place of for good.
    let free = |pos: IVec3| {
        (voxels.get(pos)).is_some_and(|state| content.state(state).replaceable)
            && voxels.kept(pos).is_none()
    };
    // A full voxel of it: a film, or a pool's top that isn't full, the
    // gravestone goes in, sharing as much as its fluid room allows.
    let hurts = |pos: IVec3| {
        (voxels.get_with_fluid(pos))
            .and_then(|(_, fluid)| fluid)
            .is_some_and(|fluid| {
                fluid.amount >= FULL_FLUID && content.contact(fluid.kind).is_some()
            })
    };
    let mut start = (0..=MAX_RISE)
        .map(|up| feet + IVec3::Y * up)
        .find(|&pos| free(pos))?;
    // Up out of a fluid that hurts, while there's room.
    for _ in 0..MAX_SURFACE {
        let above = start + IVec3::Y;
        if !hurts(start) || !free(above) {
            break;
        }
        start = above;
    }
    // The loaded world has a bottom, so this ends.
    let mut pos = start;
    loop {
        let below = pos - IVec3::Y;
        match voxels.get(below) {
            // Ground.
            Some(_) if !free(below) || hurts(below) => return Some(pos),
            Some(_) => pos = below,
            // The world below isn't loaded: no ground to be sure of.
            None => return Some(start),
        }
    }
}

/// What a gravestone's block is called in a sentence: its name in lower
/// case.
fn called(content: &Content, grave: BlockState) -> String {
    content.state(grave).name.to_lowercase()
}

/// Puts a gravestone, holding what they carried, where each survival
/// player who died this frame did.
fn make_graves(
    mut died: MessageReader<PlayerDied>,
    content: Res<Content>,
    mut voxels: Voxels,
    mut new_graves: ResMut<NewGraves>,
    mut graves: ResMut<Graves>,
    mut players: Query<(
        &Body,
        &mut Inventory,
        Option<&mut Worn>,
        Option<&mut CraftingQueue>,
        Option<&GameMode>,
        Option<&Name>,
        Option<&PlayerId>,
        Option<&mut Connection>,
    )>,
) {
    let Some(grave) = content.grave() else {
        died.clear();
        return;
    };
    for &PlayerDied { player } in died.read() {
        let Ok((body, mut inventory, mut worn, queue, mode, name, id, connection)) =
            players.get_mut(player)
        else {
            continue;
        };
        if mode.is_none_or(|mode| mode.is_creative()) {
            continue;
        }
        // What the crafting queue took was theirs.
        if let Some(mut queue) = queue
            && !queue.jobs.is_empty()
        {
            give_back(&content, &mut inventory, &queue.refund());
            queue.jobs.clear();
        }
        if inventory.is_empty() && worn.as_ref().is_none_or(|worn| worn.0.is_empty()) {
            continue;
        }
        let feet = body.position.floor().as_ivec3();
        let name = name.map_or("A player", Name::as_str);
        let Some(pos) = grave_spot(&content, &voxels, feet).filter(|&pos| voxels.set(pos, grave))
        else {
            warn!("{name} died at {feet} with nowhere for a gravestone; they keep what they had");
            continue;
        };
        info!("{name}'s gravestone is at {pos}");
        if let Some(&id) = id {
            graves.remember(pos, id);
        }
        if let Some(mut connection) = connection {
            connection.send(ServerMessage::Chat(ChatLine {
                kind: ChatKind::Notice,
                from: None,
                text: format!(
                    "What you carried is in {} at {} {} {}: use it to take it back",
                    with_article(&called(&content, grave)),
                    pos.x,
                    pos.y,
                    pos.z
                ),
            }));
        }
        // The limit goes by what they wear, now nothing (`game_mode`).
        let limit = inventory.max_weight;
        let items = GraveItems {
            carried: std::mem::replace(&mut *inventory, Inventory::new()),
            worn: (worn.as_mut())
                .filter(|worn| !worn.0.is_empty())
                .map(|worn| std::mem::take(&mut **worn))
                .unwrap_or_default(),
        };
        inventory.max_weight = limit;
        new_graves.0.insert(pos, items);
    }
}

/// A gravestone's block entity was made: if it was put for a player who
/// died, it holds what they carried.
fn fill_grave(
    add: On<Add<GraveItems>>,
    mut graves: Query<(&crate::block_entity::BlockEntity, &mut GraveItems)>,
    mut new_graves: ResMut<NewGraves>,
) {
    let Ok((entity, mut items)) = graves.get_mut(add.entity) else {
        return;
    };
    if let Some(carried) = new_graves.0.remove(&entity.pos) {
        *items = carried;
    }
}

/// A player using a gravestone takes back as much of what it holds as
/// they can carry; an emptied one is gone.
fn take_from_graves(
    content: Res<Content>,
    mut voxels: Voxels,
    index: Res<BlockEntities>,
    owners: Res<Graves>,
    mut graves: Query<&mut GraveItems>,
    // The dead take nothing back until they're up again.
    mut players: Query<
        (
            &mut UseAction,
            &mut Inventory,
            Option<&mut Worn>,
            Option<&PlayerId>,
            Option<&mut Connection>,
        ),
        Without<Dead>,
    >,
) {
    for (mut action, mut inventory, worn, id, connection) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let Some(hit) = using.target.filter(|_| !using.sneak) else {
            continue;
        };
        let Some(grave) = voxels
            .get(hit.block)
            .filter(|&state| content.is_grave(state))
        else {
            continue;
        };
        // Used: nothing is placed against it.
        action.claim();
        let Some(mut items) = (index.get(hit.block)).and_then(|entity| graves.get_mut(entity).ok())
        else {
            continue;
        };
        let own = id.is_some_and(|&id| owners.is(hit.block, id));
        if let Some(mut worn) = worn.filter(|_| own) {
            put_on_again(&content, &mut items.worn, &mut inventory, &mut worn);
        }
        // What has nowhere to go on is one more item.
        let mut left = take_all(&content, &mut items.carried, &mut inventory);
        let mut kept = Worn::default();
        for (slot, stack) in std::mem::take(&mut items.worn.0) {
            if let Some(stack) = inventory.add(&content, stack) {
                left += 1;
                kept.0.insert(slot, stack);
            }
        }
        items.worn = kept;
        if items.is_empty() {
            voxels.set(hit.block, BlockState::AIR);
        } else if let Some(mut connection) = connection {
            connection.send(ServerMessage::Chat(ChatLine {
                kind: ChatKind::Notice,
                from: None,
                text: format!(
                    "You can't carry the rest: {left} more in the {}",
                    called(&content, grave)
                ),
            }));
        }
    }
}

/// Puts on `worn` what of `from` is worn in a slot with nothing in it now,
/// and has `inventory`'s limit follow, if it has one. The rest stays.
fn put_on_again(content: &Content, from: &mut Worn, inventory: &mut Inventory, worn: &mut Worn) {
    for (slot, stack) in std::mem::take(&mut from.0) {
        let free = !worn.0.contains_key(&slot) && worn::belongs(content, &slot, &stack);
        let to = if free { &mut *worn } else { &mut *from };
        to.0.insert(slot, stack);
    }
    if inventory.max_weight.is_some() {
        inventory.max_weight = Some(max_weight(content, worn));
    }
}

/// Moves as much of `from` into `to` as `to`'s weight limit lets in, in
/// the order it's held. Returns how many items are left in `from`.
pub fn take_all(content: &Content, from: &mut Inventory, to: &mut Inventory) -> u64 {
    let mut left = Inventory::new();
    let mut count = 0;
    for stack in from.entries().to_vec() {
        if let Some(rest) = to.add(content, stack) {
            count += u64::from(rest.count);
            left.add(content, rest);
        }
    }
    *from = left;
    count
}

#[cfg(test)]
mod tests;
