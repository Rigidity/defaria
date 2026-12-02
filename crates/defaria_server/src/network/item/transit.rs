//! Items in tubes: what the item solver sends goes through the tubes, an
//! item at a time, before it arrives (see "Item networks" in
//! `docs/modding.md`).
//!
//! Each item on its way is an entity of its own, [`Carried`], shown to
//! clients ([`Replicated`], [`Kind::Carried`]) as it moves:
//!
//! - **Paths:** it leaves along the shortest path from the tube at its
//!   giver's port to the tube at its taker's, round tubes that are backed
//!   up (an item waiting at their end) if there's such a path ([`path`]), and goes through each tube at the
//!   tube's `throughput`, in blocks a second.
//! - **Room:** a tube holds at most its `capacity` of items at once. One
//!   whose next tube is full waits at the end of its own, so a busy line
//!   backs up, and an item leaves a machine only into a tube with room.
//!   Two items waiting for each other's tubes, going opposite ways, pass
//!   each other, so a tube carries items both ways.
//!   What's on its way to a slot group counts against the group's room
//!   when the solver sends more ([`route_into`](super::route_into)).
//! - **Arriving:** at the end of its last tube it goes into its taker's
//!   slot group. If it no longer fits there, or the network changed under
//!   it (a tube broken, placed or blocked), it's sent on to its taker
//!   again, or another that takes it, from where it is; with nowhere to
//!   go it waits where it is, and tries again each tick.
//! - **Breaks and freezes:** an item in a tube that's broken falls out as
//!   a dropped item, there. A frozen network (one reaching into an
//!   unloaded chunk) holds its items where they are.
//! - **Saving:** items are saved with the chunk their tube is in, as the
//!   chunk's saved entities ([`KIND`]), and despawn when it unloads; they
//!   come back with it, and find their way again.
//!
//! Nothing is made or lost: an item is taken out of one slot as it's
//! spawned and put in another as it's despawned, or dropped.

use std::collections::{BTreeMap, VecDeque};

use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use crate::{
    block_entity::{BlockEntities, BlockEntityChanged},
    dropped_item::drop_item,
    machine::MachinePorts,
    network::Networks,
    save::player::ItemNames,
    streaming::{ChunkUnloaded, ChunksSaving, SavedEntities},
};
use defaria_core::{
    block_entity::Value,
    content::{Content, Direction, Solver},
    inventory::ItemStack,
    machine::Slots,
    network::TICKS_PER_SECOND,
    replication::{Kind, Replicated},
    world::{ChunkCoord, ChunkMap, SavedEntity, VoxelChanged},
};

/// How close to the end of a tube counts as there.
const EPSILON: f32 = 1e-4;

/// The kind items in tubes are saved as with their chunk.
pub const KIND: &str = "carried";

/// An item on its way through tubes from one machine's slots to
/// another's. Its [`Transform`] is where it's drawn.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct Carried {
    /// One item.
    pub stack: ItemStack,
    /// The tube it's in.
    pub tube: IVec3,
    /// The voxel it came into the tube from: a tube, or the machine it
    /// left.
    pub behind: IVec3,
    /// How far through the tube it is, from where it came in (0) to where
    /// it goes out (1).
    pub along: f32,
    /// Where it's going, if it has somewhere.
    pub to: Option<Destination>,
    /// The tubes after this one to its destination's, in order.
    pub ahead: Vec<IVec3>,
}

/// Where an item in a tube goes: a machine's slot group, through the tube
/// on one of its faces.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Destination {
    pub machine: IVec3,
    pub face: Direction,
    /// An index into the machine's [`Slots`].
    pub group: usize,
}

impl Destination {
    /// The tube joined to it.
    pub fn tube(&self) -> IVec3 {
        self.machine + self.face.normal()
    }
}

impl Carried {
    /// The voxel it goes out of its tube into: the next tube, or its
    /// destination's machine; with neither, the middle of its tube.
    fn next(&self) -> IVec3 {
        match (self.ahead.first(), self.to) {
            (Some(&next), _) => next,
            (None, Some(to)) if to.tube() == self.tube => to.machine,
            _ => self.tube,
        }
    }

    /// Where it is: from the face it came in by, through the middle of its
    /// tube, to the face it goes out by.
    pub fn position(&self) -> DVec3 {
        let middle = self.tube.as_dvec3() + DVec3::splat(0.5);
        let face = |other: IVec3| middle + (other - self.tube).as_dvec3() * 0.5;
        let along = f64::from(self.along.clamp(0.0, 1.0));
        if along < 0.5 {
            face(self.behind).lerp(middle, along * 2.0)
        } else {
            middle.lerp(face(self.next()), (along - 0.5) * 2.0)
        }
    }
}

/// The tubes an item left on this network tick, each with how far on
/// (in tubes) it had got by the end of the tick: as far as the next item
/// into the tube gets in the same time, so a line of items keeps its
/// tubes' rate exactly, however a tube's length divides into ticks.
#[derive(Resource, Debug, Default)]
pub struct Freed(pub HashMap<IVec3, f32>);

/// Spawns an item on its way.
pub fn spawn_carried(commands: &mut Commands, carried: Carried) -> Entity {
    let at = carried.position();
    commands
        .spawn((
            Name::new("Carried item"),
            Replicated(Kind::Carried(carried.stack.item)),
            Transform::from_translation(at.as_vec3()),
            carried,
        ))
        .id()
}

/// Whether the conduit at `pos` carries items, on a network the item
/// solver runs, and how many it holds and how fast they go through it, in
/// blocks a second.
fn tube(content: &Content, networks: &Networks, pos: IVec3) -> Option<(u32, f32)> {
    let conduit = content.conduit(networks.state(pos)?)?;
    (content.networks[conduit.network].solver == Solver::Item).then(|| {
        (
            (conduit.capacity.round() as u32).max(1),
            conduit.throughput.max(0.0),
        )
    })
}

/// How many items are in each tube.
pub fn occupancy<'a>(carried: impl Iterator<Item = &'a Carried>) -> HashMap<IVec3, u32> {
    let mut counts = HashMap::new();
    for item in carried {
        *counts.entry(item.tube).or_default() += 1;
    }
    counts
}

/// What a tube's room is worked out from: the networks, the loaded
/// chunks and how many items are in each tube.
pub struct Tubes<'a> {
    pub content: &'a Content,
    pub networks: &'a Networks,
    pub map: &'a ChunkMap,
    pub counts: HashMap<IVec3, u32>,
    /// Tubes with an item waiting at their end: backed up.
    pub jammed: HashSet<IVec3>,
}

/// The tubes with an item waiting at the end: those a path goes round if
/// it can. (Not every full tube: on a busy line most are, for a moment.)
pub fn jammed<'a>(carried: impl Iterator<Item = &'a Carried>) -> HashSet<IVec3> {
    carried
        .filter(|item| item.along >= 1.0)
        .map(|item| item.tube)
        .collect()
}

impl Tubes<'_> {
    /// Whether a path may go through the tube at `pos` without waiting:
    /// it's loaded and not backed up.
    pub fn clear(&self, pos: IVec3) -> bool {
        self.map.get(ChunkCoord::split(pos).0).is_some() && !self.jammed.contains(&pos)
    }

    /// How many more items the tube at `pos` has room for: none if it
    /// isn't an item tube, or its chunk isn't loaded (items wait at the
    /// edge of the loaded world rather than go where they can't be
    /// saved).
    pub fn room(&self, pos: IVec3) -> u32 {
        if self.map.get(ChunkCoord::split(pos).0).is_none() {
            return 0;
        }
        tube(self.content, self.networks, pos).map_or(0, |(capacity, _)| {
            capacity.saturating_sub(self.counts.get(&pos).copied().unwrap_or(0))
        })
    }

    /// Whether the tube at `pos` has room for another item.
    pub fn has_room(&self, pos: IVec3) -> bool {
        self.room(pos) > 0
    }

    fn enter(&mut self, pos: IVec3) {
        *self.counts.entry(pos).or_default() += 1;
    }

    fn leave(&mut self, pos: IVec3) {
        if let Some(count) = self.counts.get_mut(&pos) {
            *count = count.saturating_sub(1);
        }
    }
}

/// The shortest path of tubes from `from` to `to` along their network,
/// both included, through tubes `room` says are clear (but `from`) if
/// there's such a path, and through any if not. `None` if they aren't
/// joined.
pub fn path(
    networks: &Networks,
    from: IVec3,
    to: IVec3,
    room: impl Fn(IVec3) -> bool,
) -> Option<Vec<IVec3>> {
    let network = networks.at(from)?;
    if networks.at(to) != Some(network) {
        return None;
    }
    search(networks, from, to, &room).or_else(|| search(networks, from, to, &|_| true))
}

fn search(
    networks: &Networks,
    from: IVec3,
    to: IVec3,
    room: &dyn Fn(IVec3) -> bool,
) -> Option<Vec<IVec3>> {
    let mut came: HashMap<IVec3, IVec3> = HashMap::new();
    let mut queue = VecDeque::from([from]);
    let mut seen = HashSet::from([from]);
    while let Some(at) = queue.pop_front() {
        if at == to {
            let mut path = vec![to];
            let mut step = to;
            while let Some(&before) = came.get(&step) {
                path.push(before);
                step = before;
            }
            path.reverse();
            return Some(path);
        }
        // Neighbours in a fixed order, so the same network always gives
        // the same path.
        let mut next: Vec<IVec3> = networks.links(at).collect();
        next.sort_by_key(|pos| (pos.x, pos.y, pos.z));
        for pos in next {
            if (pos == to || room(pos)) && seen.insert(pos) {
                came.insert(pos, at);
                queue.push_back(pos);
            }
        }
    }
    None
}

/// Whether `ahead`, from `tube`, is still a path along the network to the
/// tube of `to`, which still takes items there.
fn still_goes(
    networks: &Networks,
    ports: &MachinePorts,
    tube: IVec3,
    ahead: &[IVec3],
    to: Destination,
) -> bool {
    let Some(network) = networks.at(tube) else {
        return false;
    };
    let mut at = tube;
    for &next in ahead {
        if !networks.links(at).any(|pos| pos == next) {
            return false;
        }
        at = next;
    }
    at == to.tube()
        && ports.on(network).iter().any(|port| {
            port.pos == to.machine
                && port.face == to.face
                && port.slots == Some(to.group)
                && port.role.takes()
        })
}

/// Moves every item in a tube on by a network tick: through its tube, on
/// into the next where there's room, and into its taker at the end, or
/// on to another taker where it doesn't fit. Run on network ticks, before
/// the solver sends more, so what arrives makes room.
pub(super) fn move_carried(
    mut freed: ResMut<Freed>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    networks: Res<Networks>,
    ports: Res<MachinePorts>,
    index: Res<BlockEntities>,
    mut slots: Query<&mut Slots, Without<crate::simulation::Frozen>>,
    mut carried: Query<(Entity, &mut Carried, &mut Transform)>,
    frozen: Option<Res<crate::simulation::FrozenChunks>>,
    mut commands: Commands,
) {
    // Items in tubes out of the simulation's reach wait there (and
    // machines there take none: `slots` leaves them out).
    let frozen_at = |pos: IVec3| {
        frozen
            .as_ref()
            .is_some_and(|frozen| frozen.contains(ChunkCoord::split(pos).0.0))
    };
    freed.0.clear();
    let mut tubes = Tubes {
        content: &content,
        networks: &networks,
        map: &map,
        counts: occupancy(carried.iter().map(|(_, item, _)| item)),
        jammed: jammed(carried.iter().map(|(_, item, _)| item)),
    };
    // Those nearest their destination first, so a line moves up
    // together, each into the room the one ahead left; the same order
    // every run.
    let mut order: Vec<(Entity, usize, f32)> = carried
        .iter()
        .map(|(entity, item, _)| (entity, item.ahead.len(), item.along))
        .collect();
    order.sort_by(|a, b| a.1.cmp(&b.1).then(b.2.total_cmp(&a.2)).then(a.0.cmp(&b.0)));
    // Items at the end of a tube, waiting for the next: by their tube,
    // with the tube they want. Two waiting for each other's tubes swap.
    let mut waiting: HashMap<IVec3, (Entity, IVec3)> = carried
        .iter()
        .filter(|(_, item, _)| item.along >= 1.0)
        .filter_map(|(entity, item, _)| Some((item.tube, (entity, *item.ahead.first()?))))
        .collect();
    for (entity, ..) in order {
        let mut swap = None;
        let Ok((_, mut item, mut transform)) = carried.get_mut(entity) else {
            continue;
        };
        if frozen_at(item.tube) {
            continue;
        }
        // Waiting again below, if it still is.
        if waiting
            .get(&item.tube)
            .is_some_and(|&(waiter, _)| waiter == entity)
        {
            waiting.remove(&item.tube);
        }
        let Some(network) = networks.at(item.tube) else {
            // Its tube's gone: `spill_broken_tubes` drops it.
            continue;
        };
        if networks
            .get(network)
            .is_none_or(|network| network.is_frozen())
        {
            continue;
        }
        if item
            .to
            .is_none_or(|to| !still_goes(&networks, &ports, item.tube, &item.ahead, to))
        {
            reroute(&tubes, &ports, &index, &slots, &mut item);
        }
        let Some((_, speed)) = tube(&content, &networks, item.tube) else {
            continue;
        };
        let mut left = speed / TICKS_PER_SECOND as f32;
        while left > EPSILON {
            let step = left.min(1.0 - item.along);
            item.along += step;
            left -= step;
            // So five fifths make a whole, whatever the rounding.
            if item.along > 1.0 - EPSILON {
                item.along = 1.0;
            }
            if item.along < 1.0 {
                break;
            }
            // At the end of its tube.
            match (item.ahead.first().copied(), item.to) {
                (Some(next), _) => {
                    if !tubes.has_room(next) {
                        // One coming the other way, waiting for this
                        // tube: they pass each other.
                        if let Some(&(other, wants)) = waiting.get(&next)
                            && wants == item.tube
                            && other != entity
                        {
                            swap = Some(other);
                        }
                        waiting.insert(item.tube, (entity, next));
                        break;
                    }
                    waiting.remove(&item.tube);
                    tubes.leave(item.tube);
                    tubes.enter(next);
                    freed.0.insert(item.tube, left);
                    pass_on(&mut item);
                }
                (None, Some(to)) => {
                    if deliver(&content, &index, &mut slots, to, &item.stack) {
                        waiting.remove(&item.tube);
                        tubes.leave(item.tube);
                        freed.0.insert(item.tube, left);
                        commands.entity(entity).despawn();
                    } else {
                        // It doesn't fit: somewhere else, next tick.
                        item.to = None;
                    }
                    break;
                }
                (None, None) => break,
            }
        }
        let at = item.position().as_vec3();
        if transform.translation != at {
            transform.translation = at;
        }
        let tube = item.tube;
        // The other must still be waiting for this one's tube, at the end
        // of its own.
        if let Some(other) = swap
            && carried
                .get(other)
                .is_ok_and(|(_, other, _)| other.along >= 1.0 && other.ahead.first() == Some(&tube))
            && let Ok([(_, mut item, mut here), (_, mut other, mut there)]) =
                carried.get_many_mut([entity, other])
        {
            waiting.remove(&item.tube);
            waiting.remove(&other.tube);
            pass_on(&mut item);
            pass_on(&mut other);
            here.translation = item.position().as_vec3();
            there.translation = other.position().as_vec3();
        }
    }
}

/// Moves an item at the end of its tube into the next on its path.
fn pass_on(item: &mut Carried) {
    item.behind = item.tube;
    item.tube = item.ahead.remove(0);
    item.along = 0.0;
}

/// Puts an item into its destination's slot group, if it's still there
/// and takes it. Whether it went in.
fn deliver(
    content: &Content,
    index: &BlockEntities,
    slots: &mut Query<&mut Slots, Without<crate::simulation::Frozen>>,
    to: Destination,
    stack: &ItemStack,
) -> bool {
    let Some(mut slots) = index.get(to.machine).and_then(|e| slots.get_mut(e).ok()) else {
        return false;
    };
    let Some(group) = slots.0.get(to.group) else {
        return false;
    };
    if group.room_for(content, stack) < stack.count {
        return false;
    }
    let left = slots.0[to.group].insert(content, stack.clone());
    debug_assert!(left.is_none(), "it had room");
    true
}

/// Finds an item somewhere to go from where it is: its own destination if
/// that's still joined, or else the first taker on its network (by the
/// order they're listed) that takes it and has room, by a path from its
/// tube. With none, it has nowhere to go for now.
fn reroute(
    tubes: &Tubes,
    ports: &MachinePorts,
    index: &BlockEntities,
    slots: &Query<&mut Slots, Without<crate::simulation::Frozen>>,
    item: &mut Carried,
) {
    let (content, networks) = (tubes.content, tubes.networks);
    let room = |pos: IVec3| tubes.clear(pos);
    let Some(network) = networks.at(item.tube) else {
        return;
    };
    let mut choices: Vec<Destination> = Vec::new();
    if let Some(to) = item.to {
        choices.push(to);
    }
    for port in ports.on(network) {
        let Some(group) = port.slots else { continue };
        if !port.role.takes() {
            continue;
        }
        let machine = content.machine(port.state);
        let passes = machine.is_some_and(|machine| {
            port.filter
                .and_then(|filter| machine.filters.get(filter))
                .is_none_or(|filter| filter.passes(item.stack.item))
                && content.slot_group_takes(machine, group, item.stack.item)
        });
        let fits = index
            .get(port.pos)
            .and_then(|entity| slots.get(entity).ok())
            .and_then(|slots| slots.0.get(group))
            .is_some_and(|group| group.room_for(content, &item.stack) > 0);
        if passes && fits {
            choices.push(Destination {
                machine: port.pos,
                face: port.face,
                group,
            });
        }
    }
    for to in choices {
        if let Some(path) = path(networks, item.tube, to.tube(), room) {
            item.to = Some(to);
            item.ahead = path[1..].to_vec();
            return;
        }
    }
    item.to = None;
    item.ahead.clear();
}

/// An item in a tube that's broken (or replaced by anything that isn't a
/// tube on its network) falls out as a dropped item, there.
pub(super) fn spill_broken_tubes(
    mut changes: MessageReader<VoxelChanged>,
    content: Res<Content>,
    carried: Query<(Entity, &Carried)>,
    mut commands: Commands,
) {
    let broken: HashSet<IVec3> = changes
        .read()
        .filter(|change| {
            let item_tube = |state| {
                content
                    .conduit(state)
                    .is_some_and(|c| content.networks[c.network].solver == Solver::Item)
            };
            item_tube(change.before) && !item_tube(change.after)
        })
        .map(|change| change.pos)
        .collect();
    if broken.is_empty() {
        return;
    }
    for (entity, item) in &carried {
        if broken.contains(&item.tube) {
            let at = item.tube.as_dvec3() + DVec3::new(0.5, 0.25, 0.5);
            drop_item(&mut commands, item.stack.clone(), at, DVec3::ZERO, 0.0);
            commands.entity(entity).despawn();
        }
    }
}

/// Writes each chunk being saved's items in tubes into its
/// [`SavedEntities`], and notes the chunks whose items changed since.
pub(super) fn record_carried(
    saving: Res<ChunksSaving>,
    content: Res<Content>,
    carried: Query<&Carried>,
    mut chunks: Query<(&ChunkCoord, &mut SavedEntities)>,
    mut changed: MessageWriter<BlockEntityChanged>,
) {
    if saving.unloading.is_empty() && !saving.loaded {
        return;
    }
    let names = ItemNames::new(&content);
    let mut by_chunk: HashMap<IVec3, Vec<SavedEntity>> = HashMap::new();
    for item in &carried {
        let Some(data) = save(&names, item) else {
            continue;
        };
        let chunk = ChunkCoord::split(item.tube).0.0;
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

fn ivec(pos: IVec3) -> Value {
    Value::List([pos.x, pos.y, pos.z].map(|n| Value::Int(n.into())).to_vec())
}

fn read_ivec(value: Option<&Value>) -> Option<IVec3> {
    let Some(Value::List(xyz)) = value else {
        return None;
    };
    let n = |i: usize| match xyz.get(i)? {
        Value::Int(n) => i32::try_from(*n).ok(),
        _ => None,
    };
    (xyz.len() == 3).then_some(IVec3::new(n(0)?, n(1)?, n(2)?))
}

/// An item in a tube's saved form: what it is, where and where it's
/// going (its path is worked out again).
fn save(names: &ItemNames, item: &Carried) -> Option<Value> {
    let mut table = BTreeMap::new();
    table.insert(
        "item".into(),
        Value::Text(names.name(item.stack.item)?.to_owned()),
    );
    table.insert("tube".into(), ivec(item.tube));
    table.insert("behind".into(), ivec(item.behind));
    table.insert("along".into(), Value::Float(item.along.into()));
    if let Some(to) = item.to {
        table.insert("to".into(), ivec(to.machine));
        table.insert("face".into(), Value::Text(to.face.name().into()));
        table.insert("group".into(), Value::Int(to.group as i64));
    }
    Some(Value::Table(table))
}

/// An item in a tube from its saved form; `None` (with a warning) for one
/// that can't be read or whose item no mod defines.
fn load(names: &ItemNames, data: &Value) -> Option<Carried> {
    let Value::Table(table) = data else {
        warn!("dropped a saved item in a tube that isn't a table");
        return None;
    };
    let name = match table.get("item") {
        Some(Value::Text(name)) => name.as_str(),
        _ => {
            warn!("dropped a saved item in a tube that doesn't say what it is");
            return None;
        }
    };
    let Some(item) = names.item(name) else {
        warn!("dropped a saved `{name}` in a tube: no mod defines it");
        return None;
    };
    let (Some(tube), Some(behind)) = (read_ivec(table.get("tube")), read_ivec(table.get("behind")))
    else {
        warn!("dropped a saved `{name}` in a tube that doesn't say where it is");
        return None;
    };
    let along = match table.get("along") {
        Some(Value::Float(x)) if x.is_finite() => (*x as f32).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let face = match table.get("face") {
        Some(Value::Text(face)) => Direction::ALL.into_iter().find(|d| d.name() == face),
        _ => None,
    };
    let group = match table.get("group") {
        Some(Value::Int(group)) => usize::try_from(*group).ok(),
        _ => None,
    };
    let to = match (read_ivec(table.get("to")), face, group) {
        (Some(machine), Some(face), Some(group)) => Some(Destination {
            machine,
            face,
            group,
        }),
        _ => None,
    };
    Some(Carried {
        stack: ItemStack::one(item),
        tube,
        behind,
        along,
        to,
        ahead: Vec::new(),
    })
}

/// Spawns the items in tubes a chunk was loaded with, and takes them out
/// of what it keeps to save again (they're written afresh as it saves).
/// The chunk's saved entities are put on it as [`SavedEntities`] as it
/// spawns (`dropped_item`).
pub(super) fn spawn_saved_carried(
    add: On<Add<SavedEntities>>,
    mut chunks: Query<&mut SavedEntities>,
    content: Res<Content>,
    mut commands: Commands,
) {
    let Ok(mut saved) = chunks.get_mut(add.entity) else {
        return;
    };
    if !saved.0.iter().any(|entity| entity.kind == KIND) {
        return;
    }
    let names = ItemNames::new(&content);
    for entity in std::mem::take(&mut saved.bypass_change_detection().0) {
        if entity.kind != KIND {
            saved.bypass_change_detection().0.push(entity);
            continue;
        }
        if let Some(item) = load(&names, &entity.data) {
            // Saved again as the chunk next saves; kept until then.
            saved.bypass_change_detection().0.push(entity);
            spawn_carried(&mut commands, item);
        }
    }
}

/// Items in tubes in chunks that unloaded go with them (saved first).
pub(super) fn despawn_unloaded_carried(
    mut unloaded: MessageReader<ChunkUnloaded>,
    mut commands: Commands,
    carried: Query<(Entity, &Carried)>,
) {
    let gone: HashSet<IVec3> = unloaded.read().map(|unloaded| unloaded.0.0).collect();
    if gone.is_empty() {
        return;
    }
    for (entity, item) in &carried {
        if gone.contains(&ChunkCoord::split(item.tube).0.0) {
            commands.entity(entity).despawn();
        }
    }
}

/// What's on its way to each slot group, by its machine's block entity and
/// the group's index: copies of the items, for the solver to count against
/// the group's room.
pub fn incoming<'a>(
    index: &BlockEntities,
    carried: impl Iterator<Item = &'a Carried>,
) -> HashMap<(Entity, usize), Vec<ItemStack>> {
    let mut incoming: HashMap<(Entity, usize), Vec<ItemStack>> = HashMap::new();
    for item in carried {
        if let Some(to) = item.to
            && let Some(entity) = index.get(to.machine)
        {
            incoming
                .entry((entity, to.group))
                .or_default()
                .push(item.stack.clone());
        }
    }
    incoming
}
