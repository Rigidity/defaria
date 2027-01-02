//! The item solver: tubes carry items from machines' slots to other
//! machines' slots, on networks whose kind has `solver: "item"`.
//!
//! Items travel through the tubes ([`transit`]; see `docs/decisions.md`):
//! a network sends up to its rate in items a second, the throughput of
//! its slowest tube, each into the tube at its giver's port, on its way
//! to its taker. Each network tick (20 a second, [`NetworkClock`], after
//! the energy solver) it gets its share of that rate as credit, and sends
//! one item for each whole one:
//!
//! - from a port that gives ([`PortRole::gives`]: `output` and `store`)
//!   to one that takes (`input` and `store`), never between two `store`s
//!   (which would pass items back and forth for ever) or within one slot
//!   group;
//! - to `input`s of machines that use items first, then to storage the
//!   player has keep only some kinds ([`Keep::only`](defaria_core::machine::Keep)), then to other
//!   storage's `input`s, and last to `store`s, so machines are fed first,
//!   each kind goes to the storage it's for, and the rest takes what's
//!   left ([`Turn`]);
//! - round-robin: each move starts looking after the giver and the taker
//!   the last one used, so items spread across every port that takes them;
//! - through the ports' filters ([`ItemFilter`]): an output offers, and an
//!   input takes, only what passes its filter;
//! - into a recipe machine's input groups only what one of its recipes
//!   takes ([`Content::slot_group_takes`]), so a furnace never fills with
//!   glass; into one whose recipes the player chooses only what the chosen
//!   one needs, and a few times that; and into storage what the player has
//!   it keep ([`Orders`]). An item nothing takes stays where it is, and the
//!   next one is tried.
//!
//! A frozen network sends nothing. An item is taken out of its giver's
//! slot as it's sent and put in its taker's as it arrives (or dropped,
//! if its tube is broken), so none are made or lost.
//!
//! A network with nothing it can send looks again only when something
//! that may let it has changed ([`Changes`], and the items in its tubes),
//! so one that's idle or full costs next to nothing, however big it is.
//!
//! Creative machines with `emits` ([`ItemSource`]) keep a slot group full
//! of an item, out of nothing, for networks to carry away.

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use super::{
    Limits, NetworkAppExt, NetworkId, NetworkLimits, NetworkMap, NetworkState, NetworkSystems,
    Networks, Share,
    last_second::NetworksMoved,
    tick::{NetworkClock, NetworkTick, on_network_tick},
};
mod changes;
mod pace;
pub mod transit;

use crate::{
    block_entity::RegisterBlockEntityPart,
    machine::{MachinePortRef, MachinePorts},
    streaming::{BeforeChunkSave, SaveOnExit, UnloadChunks},
};
use changes::{Changes, CountChanges, Stamp};
use defaria_core::{
    block_entity::{BlockEntityPart, Value},
    content::{BlockState, Content, Direction, ItemFilter, ItemState, Machine, PortRole, Solver},
    inventory::{ItemStack, model::is_unique},
    machine::{Load, Orders, SlotGroup, Slots},
    world::ChunkMap,
};
pub use pace::Pace;
use transit::{Carried, Destination, Tubes, occupancy, path, spawn_carried};

/// The most items one network moves in one tick, however fast its tubes.
pub const MAX_MOVES_PER_TICK: u32 = 64;

pub struct ItemNetworkPlugin;

impl Plugin for ItemNetworkPlugin {
    fn build(&self, app: &mut App) {
        app.add_network_state::<ItemRouting>()
            .init_resource::<ItemsSent>()
            .init_resource::<Changes>()
            .register_block_entity_part::<ItemSource>()
            .register_type::<transit::Carried>()
            .init_resource::<transit::Freed>()
            .add_observer(transit::spawn_saved_carried)
            .add_systems(
                Update,
                (
                    // While the broken tube's still on its network.
                    transit::spill_broken_tubes.before(NetworkSystems),
                    transit::record_carried.in_set(BeforeChunkSave),
                    transit::despawn_unloaded_carried.after(UnloadChunks),
                ),
            )
            .add_systems(SaveOnExit, transit::record_carried.in_set(BeforeChunkSave))
            .add_systems(
                FixedUpdate,
                (
                    changes::count_changes,
                    transit::move_carried,
                    move_items,
                    emit_items,
                )
                    .chain()
                    // So items that arrive in a machine are there for its
                    // recipe on the same tick: recipes run in
                    // `NetworkTick::Machines`, after this.
                    .in_set(NetworkTick::Solve)
                    .run_if(on_network_tick)
                    .in_set(ItemSystems),
            );
    }
}

/// Where the item solver runs, in `FixedUpdate`: in
/// [`NetworkTick::Solve`], after the energy solver and before recipe
/// machines, on network ticks.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ItemSystems;

/// Where an item network's round-robin is, and the credit it has saved up
/// toward its next move. Nothing in it is an item, so merging keeps one
/// network's and splitting starts the parts afresh.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemRouting {
    /// Items it may move, in thousandths, counted out a tick at a time as
    /// energy is ([`NetworkClock::share`]), so a rate holds exactly over
    /// each second.
    pub credit: u64,
    pub cursor: Cursor,
    /// What a machine had to send when it last looked, if it could send
    /// nothing.
    pub unsent: Option<Unsent>,
    /// How fast it's sent lately, and the last item it did.
    pub pace: Pace,
    pub last_sent: Option<ItemState>,
}

/// An item that an `output` offers and nothing took. (What's in a `store`
/// may stay there.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsent {
    pub item: ItemState,
    /// Whether something would take it, if it had room.
    pub wanted: bool,
}

/// The round-robin: the giver and taker after which the next move starts
/// looking, as positions among a network's givers and takers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cursor {
    pub giver: usize,
    pub taker: usize,
}

impl NetworkState for ItemRouting {
    fn merge(&mut self, other: Self) {
        self.credit = self.credit.max(other.credit);
        self.pace.merge(other.pace);
        self.last_sent = self.last_sent.or(other.last_sent);
    }

    fn split(self, parts: &[Share], _: Share) -> Vec<Self> {
        vec![Self::default(); parts.len()]
    }
}

/// How many items each network sent on their way over the last second.
pub type ItemsSent = NetworksMoved<u32>;

/// How many items a second a network with these `limits` sends, at most.
pub fn item_rate(limits: &Limits) -> f32 {
    let most = MAX_MOVES_PER_TICK * defaria_core::network::TICKS_PER_SECOND;
    limits.throughput.min(most as f32)
}

/// A creative machine's endless supply (its block's `emits`): its slot
/// group `slots` is kept full of `item`. Worked out from the block, so
/// not saved.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq, Default)]
#[reflect(Component)]
pub struct ItemSource {
    /// The item's id.
    pub item: String,
    /// The slot group, an index into the machine's [`Slots`].
    pub slots: usize,
}

impl BlockEntityPart for ItemSource {
    const KEY: &'static str = "item_source";
    const SAVED: bool = false;

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let emits = content.machine(state)?.emits.as_ref()?;
        Some(Self {
            item: emits.item.clone(),
            slots: emits.slots,
        })
    }

    fn save(&self, _: &Content) -> Value {
        Value::Table(Default::default())
    }

    fn load(_: &Value, _: u32, state: BlockState, content: &Content) -> Option<Self> {
        Self::new(state, content)
    }
}

/// Tops up every [`ItemSource`]'s slot group.
fn emit_items(
    content: Res<Content>,
    mut sources: Query<(&ItemSource, &mut Slots), Without<crate::simulation::Frozen>>,
) {
    for (source, mut slots) in &mut sources {
        let Some(item) = content.default_item(&source.item) else {
            continue;
        };
        let Some(group) = slots.0.get(source.slots) else {
            continue;
        };
        let room = group.room_for(&content, &ItemStack::one(item));
        if room > 0 {
            slots.0[source.slots].insert(&content, ItemStack::new(item, room));
        }
    }
}

/// Sends items along every running item network, as far as its credit
/// goes: each into the tube at its giver's port, on its way to its taker
/// (see [`transit`]).
fn move_items(
    content: Res<Content>,
    clock: Res<NetworkClock>,
    networks: Res<Networks>,
    ports: Res<MachinePorts>,
    limits: Res<NetworkLimits>,
    mut count: CountChanges,
    mut idle: Local<HashMap<NetworkId, (Stamp, u64)>>,
    mut routing: ResMut<NetworkMap<ItemRouting>>,
    mut items_sent: ResMut<ItemsSent>,
    mut slots: Query<&mut Slots, Without<crate::simulation::Frozen>>,
    orders: Query<&Orders>,
    carried: Query<(Entity, &Carried)>,
    freed: Res<transit::Freed>,
    map: Res<ChunkMap>,
    mut commands: Commands,
) {
    // (So it holds only networks there are.)
    if networks.is_changed() {
        idle.clear();
        items_sent.retain(&networks);
    }
    let tallies = transit::tallies(&networks, carried.iter());
    let items = || carried.iter().map(|(_, item)| item);
    // The tubes and what's in them, once a network needs them.
    let mut tubes_now = None;
    let mut ids: Vec<NetworkId> = ports.iter().map(|(id, _)| id).collect();
    ids.sort();
    for id in ids {
        let Some(network) = networks.get(id) else {
            continue;
        };
        if content.networks[network.kind()].solver != Solver::Item || network.is_frozen() {
            continue;
        }
        let Some(limits) = limits.0.get(&id) else {
            continue;
        };
        let state = routing.get_mut(id);
        let step = clock.share((item_rate(limits) as f64 * 1000.0).round() as u64);
        // Saving up no more than a tick and one item, so a network that
        // waited doesn't then move a burst.
        state.credit = (state.credit + step).min(step + 1000);
        let budget = ((state.credit / 1000) as u32).min(MAX_MOVES_PER_TICK);
        // Nothing it could send, and nothing's changed since.
        let now = (count.changes.on(id), tallies.get(&id).copied().unwrap_or(0));
        if budget == 0 || idle.get(&id) == Some(&now) {
            continue;
        }
        let (tubes, incoming) = tubes_now.get_or_insert_with(|| {
            let tubes = Tubes {
                content: &content,
                networks: &networks,
                map: &map,
                counts: occupancy(items()),
                jammed: transit::jammed(items()),
            };
            (tubes, transit::incoming(&count.index, items()))
        });
        let (keys, mut groups, mut endpoints) = gather(&content, ports.on(id), &slots, &orders);
        // A port sends only into the room its tube has.
        for endpoint in &mut endpoints {
            if let Some(at) = endpoint.at {
                endpoint.room = Some(tubes.room(at.tube()));
            }
        }
        // Room counts what's on its way.
        let mut rooms = groups.clone();
        for (key, room) in keys.iter().zip(&mut rooms) {
            for &stack in incoming.get(key).into_iter().flatten() {
                room.insert(&content, stack.clone());
            }
        }
        let moves = route_into(
            &content,
            &mut groups,
            &mut rooms,
            &endpoints,
            &mut state.cursor,
            budget,
        );
        state.unsent = None;
        if moves.is_empty() {
            state.unsent = to_send(&content, &groups, &endpoints);
            idle.insert(id, now);
            continue;
        }
        let mut sent = 0;
        for moved in moves {
            let (giver, taker) = (&endpoints[moved.giver], &endpoints[moved.taker]);
            let (Some(from), Some(to)) = (giver.at, taker.at) else {
                continue;
            };
            let first = from.tube();
            let to = Destination {
                machine: to.machine,
                face: to.face,
                group: to.group,
            };
            let way = tubes
                .has_room(first)
                .then(|| path(&networks, first, to.tube(), |pos| tubes.clear(pos)))
                .flatten();
            let Some(way) = way else {
                // No room to leave, or no way there: it stays, even where it
                // couldn't be put now (a group whose mod changed).
                groups[giver.group].put_back(moved.slot, moved.stack);
                continue;
            };
            *tubes.counts.entry(first).or_default() += 1;
            state.last_sent = Some(moved.stack.item);
            spawn_carried(
                &mut commands,
                Carried {
                    stack: moved.stack,
                    tube: first,
                    behind: from.machine,
                    // As far as it got since the one before it left.
                    along: freed.0.get(&first).copied().unwrap_or(0.0).min(0.999),
                    to: Some(to),
                    ahead: way[1..].to_vec(),
                },
            );
            sent += 1;
        }
        state.credit -= u64::from(sent) * 1000;
        *items_sent.on(id, limits, clock.ticks) = sent;
        if sent > 0 {
            state.pace.send(sent, clock.ticks);
        }
        for ((entity, index), group) in keys.into_iter().zip(groups) {
            if let Ok(mut slots) = slots.get_mut(entity)
                && slots.0[index] != group
            {
                slots.0[index] = group;
                count.slots_of(entity);
            }
        }
    }
}

/// One machine port on an item network, for [`route`].
#[derive(Debug, Clone, Copy)]
pub struct Endpoint<'a> {
    /// Its slot group: an index into the groups `route` is given.
    pub group: usize,
    pub role: PortRole,
    pub filter: Option<&'a ItemFilter>,
    /// Its machine and the slot group's index in it, for what the group
    /// takes ([`Content::slot_group_takes`]: a recipe machine's input
    /// groups take only what one of its recipes takes).
    pub machine: Option<(&'a Machine, usize)>,
    /// What the player has told its machine.
    pub orders: Option<&'a Orders>,
    /// Where it is in the world: its machine, the face its tube is on,
    /// its block entity and the slot group's index in it. `None` in tests
    /// of routing alone.
    pub at: Option<PortAt>,
    /// How many items it can send this tick: the room in the tube at its
    /// port. `None`, as many as the budget.
    pub room: Option<u32>,
}

/// Where a port is, for items sent through tubes from or to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortAt {
    pub machine: IVec3,
    pub face: Direction,
    pub entity: Entity,
    pub group: usize,
}

impl PortAt {
    /// The tube joined to it.
    pub fn tube(&self) -> IVec3 {
        self.machine + self.face.normal()
    }
}

/// An item [`route_into`] sends: one, from the giver endpoint to the
/// taker endpoint (indices into the endpoints).
#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub giver: usize,
    pub taker: usize,
    /// The slot of the giver's group it was in.
    pub slot: usize,
    pub stack: ItemStack,
}

/// Copies the slot groups a network's ports use (each once, however many
/// ports share it), with the ports as [`Endpoint`]s on them.
fn gather<'a>(
    content: &'a Content,
    ports: &[MachinePortRef],
    slots: &Query<&mut Slots, Without<crate::simulation::Frozen>>,
    orders: &'a Query<&Orders>,
) -> (Vec<(Entity, usize)>, Vec<SlotGroup>, Vec<Endpoint<'a>>) {
    let mut keys: Vec<(Entity, usize)> = Vec::new();
    let mut known: HashMap<(Entity, usize), usize> = HashMap::new();
    let mut groups = Vec::new();
    let mut endpoints = Vec::new();
    for port in ports {
        let (Some(entity), Some(index)) = (port.entity, port.slots) else {
            continue;
        };
        let group = match known.get(&(entity, index)) {
            Some(&group) => group,
            None => {
                let Some(group) = slots.get(entity).ok().and_then(|s| s.0.get(index)) else {
                    continue;
                };
                known.insert((entity, index), groups.len());
                keys.push((entity, index));
                groups.push(group.clone());
                groups.len() - 1
            }
        };
        endpoints.extend(Endpoint::of(content, port, orders, group));
    }
    (keys, groups, endpoints)
}

/// When a port gets its turn to take an item, the first here first: see the
/// module's docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Turn {
    /// A machine that uses it.
    Machine,
    /// Storage that's told to keep only some kinds.
    Kept,
    /// Other storage, by an `input`.
    Storage,
    /// A `store`.
    Store,
}

impl Turn {
    const ALL: [Self; 4] = [Self::Machine, Self::Kept, Self::Storage, Self::Store];
}

impl<'a> Endpoint<'a> {
    /// The end `port` is, on slot group `group` of those being routed.
    /// `None` for a port with no slots.
    fn of(
        content: &'a Content,
        port: &MachinePortRef,
        orders: &'a Query<&Orders>,
        group: usize,
    ) -> Option<Self> {
        let (entity, index) = (port.entity?, port.slots?);
        Some(Self {
            group,
            role: port.role,
            filter: port.item_filter(content),
            machine: content.machine(port.state).map(|machine| (machine, index)),
            orders: orders.get(entity).ok(),
            at: Some(PortAt {
                machine: port.pos,
                face: port.face,
                entity,
                group: index,
            }),
            room: None,
        })
    }

    /// Whether it lets `item` through, and its machine takes it there if it
    /// has room.
    fn accepts(&self, content: &Content, item: ItemState) -> bool {
        self.filter.is_none_or(|filter| filter.passes(item))
            && (self.machine)
                .is_none_or(|(machine, index)| content.brings(machine, index, item, self.orders))
    }

    /// When it gets its turn to take an item.
    fn turn(&self) -> Turn {
        let kept = (self.orders.zip(self.machine))
            .and_then(|(orders, (machine, group))| orders.kept(machine, group))
            .is_some_and(|keep| keep.only.is_some());
        let storage = (self.machine)
            .and_then(|(machine, index)| machine.slots.get(index))
            .is_some_and(|group| group.storage);
        match self.role {
            _ if kept => Turn::Kept,
            PortRole::Store => Turn::Store,
            // (Energy's aren't on an item network.)
            PortRole::Input | PortRole::Output | PortRole::Produce | PortRole::Consume => {
                if storage {
                    Turn::Storage
                } else {
                    Turn::Machine
                }
            }
        }
    }

    /// Whether another of `stack` may be sent to it, whose group holds
    /// `there`, as full as `load`.
    fn has_room(
        &self,
        content: &Content,
        stack: &ItemStack,
        there: &SlotGroup,
        load: Load,
    ) -> bool {
        there.room_beside(content, stack, load) > 0
            && (self.machine)
                .and_then(|(machine, index)| {
                    content.brings_up_to(machine, index, stack, self.orders, there)
                })
                .is_none_or(|more| more > 0)
    }
}

/// An item in `groups` that an `output` of `endpoints` offers: the first
/// that none of them would ever take, or else the first.
fn to_send(content: &Content, groups: &[SlotGroup], endpoints: &[Endpoint]) -> Option<Unsent> {
    let outputs = (endpoints.iter()).filter(|endpoint| endpoint.role == PortRole::Output);
    let mut first = None;
    for giver in outputs {
        for stack in groups[giver.group].slots.iter().flatten() {
            let item = stack.item;
            if giver.filter.is_some_and(|filter| !filter.passes(item)) {
                continue;
            }
            let wanted = endpoints.iter().any(|taker| {
                taker.role.takes()
                    && taker.group != giver.group
                    && taker.accepts(content, item)
                    // Were it empty: a recipe takes nothing that's worn.
                    && groups[taker.group].slot_size(content, stack) > 0
            });
            let unsent = Unsent { item, wanted };
            if !wanted {
                return Some(unsent);
            }
            first = first.or(Some(unsent));
        }
    }
    first
}

/// Moves up to `budget` items, one at a time, between `groups` through
/// `endpoints` (see the module's docs for which way), and returns how many
/// it moved: fewer when nothing more can go anywhere. Each goes straight
/// into its taker's group: routing alone, as [`route_into`] does it.
pub fn route(
    content: &Content,
    groups: &mut [SlotGroup],
    endpoints: &[Endpoint],
    cursor: &mut Cursor,
    budget: u32,
) -> u32 {
    let mut rooms = groups.to_vec();
    let moves = route_into(content, groups, &mut rooms, endpoints, cursor, budget);
    for moved in &moves {
        let left = groups[endpoints[moved.taker].group].insert(content, moved.stack.clone());
        debug_assert!(left.is_none(), "it had room");
    }
    moves.len() as u32
}

/// Picks up to `budget` items to send, one at a time, from `groups`
/// through `endpoints` (see the module's docs for which way), taking each
/// out of its giver's group. Room is looked for in `rooms`, copies of the
/// groups with what's already on its way to them in, and each item sent
/// goes into its taker's copy there, so nothing is sent where there won't
/// be room when it arrives.
pub fn route_into(
    content: &Content,
    groups: &mut [SlotGroup],
    rooms: &mut [SlotGroup],
    endpoints: &[Endpoint],
    cursor: &mut Cursor,
    budget: u32,
) -> Vec<Move> {
    let givers: Vec<usize> = (0..endpoints.len())
        .filter(|&i| endpoints[i].role.gives())
        .collect();
    let takers: Vec<usize> = (0..endpoints.len())
        .filter(|&i| endpoints[i].role.takes())
        .collect();
    let turns: Vec<Turn> = takers.iter().map(|&t| endpoints[t].turn()).collect();
    let mut moves = Vec::new();
    if givers.is_empty() || takers.is_empty() {
        return moves;
    }
    // Items found to go nowhere, for the rest of this call: room only goes
    // as items are sent, so what nothing took, nothing will. But for a
    // taker the giver was kept from: its own group's, or, for a store,
    // other stores. (Room for a unique item is an empty slot, whatever its
    // data, and the weight to spare, so one stands for all that weigh as
    // much, however many there are; but a worn one not for those as they're
    // made, which go where it may not.)
    struct Refused {
        stack: ItemStack,
        store: bool,
        own: Option<usize>,
    }
    let mut refused: HashMap<ItemState, Vec<Refused>> = HashMap::new();
    let taking: HashSet<usize> = takers.iter().map(|&t| endpoints[t].group).collect();
    let mut loads: Vec<_> = rooms.iter().map(|group| group.load(content)).collect();
    let mut room: Vec<Option<u32>> = endpoints.iter().map(|endpoint| endpoint.room).collect();
    let passes = |endpoint: &Endpoint, stack: &ItemStack| {
        endpoint
            .filter
            .is_none_or(|filter| filter.passes(stack.item))
    };
    'moves: while (moves.len() as u32) < budget {
        for g in 0..givers.len() {
            let g = (cursor.giver + g) % givers.len();
            let giver = &endpoints[givers[g]];
            if room[givers[g]] == Some(0) {
                continue;
            }
            for slot in 0..groups[giver.group].slots.len() {
                let Some(stack) = &groups[giver.group].slots[slot] else {
                    continue;
                };
                if !passes(giver, stack) {
                    continue;
                }
                let store = giver.role == PortRole::Store;
                let known = refused.get(&stack.item).into_iter().flatten();
                if known.into_iter().any(|no| {
                    (no.stack.same_kind(stack)
                        || is_unique(content, stack.item)
                            && !no.stack.is_loaded()
                            && !stack.is_loaded()
                            && (no.stack.is_plain() || !stack.is_plain())
                            && no.stack.weight_each(content) <= stack.weight_each(content))
                        && (store || !no.store)
                        && no.own.is_none_or(|own| own == giver.group)
                }) {
                    continue;
                }
                for now in Turn::ALL {
                    for t in 0..takers.len() {
                        let t = (cursor.taker + t) % takers.len();
                        let taker = &endpoints[takers[t]];
                        if turns[t] != now
                            || taker.group == giver.group
                            || (store && taker.role == PortRole::Store)
                            || !taker.accepts(content, stack.item)
                            || !taker.has_room(
                                content,
                                stack,
                                &rooms[taker.group],
                                loads[taker.group],
                            )
                        {
                            continue;
                        }
                        let taken = groups[giver.group].take(slot, 1).expect("the slot has one");
                        let left = rooms[taker.group].insert(content, taken.clone());
                        debug_assert!(left.is_none(), "it had room");
                        loads[taker.group] = rooms[taker.group].load(content);
                        if let Some(room) = &mut room[givers[g]] {
                            *room -= 1;
                        }
                        moves.push(Move {
                            giver: givers[g],
                            taker: takers[t],
                            slot,
                            stack: taken,
                        });
                        cursor.giver = (g + 1) % givers.len();
                        cursor.taker = (t + 1) % takers.len();
                        continue 'moves;
                    }
                }
                refused.entry(stack.item).or_default().push(Refused {
                    stack: stack.clone(),
                    store,
                    own: Some(giver.group).filter(|own| taking.contains(own)),
                });
            }
        }
        break;
    }
    moves
}

#[cfg(test)]
mod tests;
