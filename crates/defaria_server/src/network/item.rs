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
//! - to `input`s before `store`s, so machines are fed first and storage
//!   takes what's left;
//! - round-robin: each move starts looking after the giver and the taker
//!   the last one used, so items spread across every port that takes them;
//! - through the ports' filters ([`ItemFilter`]): an output offers, and an
//!   input takes, only what passes its filter;
//! - into a recipe machine's input groups only what one of its recipes
//!   takes ([`Content::slot_group_takes`]), so a furnace never fills with
//!   glass. An item nothing takes stays where it is, and the next one is
//!   tried.
//!
//! A frozen network sends nothing. An item is taken out of its giver's
//! slot as it's sent and put in its taker's as it arrives (or dropped,
//! if its tube is broken), so none are made or lost.
//!
//! Creative machines with `emits` ([`ItemSource`]) keep a slot group full
//! of an item, out of nothing, for networks to carry away.

use bevy::{platform::collections::HashMap, prelude::*};

use super::{
    NetworkAppExt, NetworkId, NetworkMap, NetworkState, NetworkSystems, Networks, Share,
    tick::{NetworkClock, NetworkTick, on_network_tick},
};
pub mod transit;

use crate::{
    block_entity::{BlockEntities, RegisterBlockEntityPart},
    machine::{MachinePortRef, MachinePorts},
    streaming::{BeforeChunkSave, SaveOnExit, UnloadChunks},
};
use defaria_core::{
    block_entity::{BlockEntityPart, Value},
    content::{BlockState, Content, Direction, ItemFilter, Machine, PortRole, Solver},
    inventory::ItemStack,
    machine::{MachineActive, SlotGroup, Slots},
    world::ChunkMap,
};
use transit::{Carried, Destination, Tubes, occupancy, path, spawn_carried};

/// Only flow-driven machines listen for fluid movement. Inertia belongs
/// to this placement and disappears on unload or replacement.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq)]
#[reflect(Component)]
struct FlowDrive {
    fluid: String,
    remaining: std::time::Duration,
}

impl BlockEntityPart for FlowDrive {
    const KEY: &'static str = "flow_drive";
    const SAVED: bool = false;
    fn new(state: BlockState, content: &Content) -> Option<Self> {
        Some(Self {
            fluid: content.machine(state)?.flow_drive.clone()?,
            ..default()
        })
    }
    fn save(&self, _: &Content) -> Value {
        Value::Table(default())
    }
    fn load(_: &Value, _: u32, state: BlockState, content: &Content) -> Option<Self> {
        Self::new(state, content)
    }
}

/// Sample every physics step, including steps between network ticks.
fn drive_outputs(
    content: Res<Content>,
    time: Res<Time<Fixed>>,
    mut changes: MessageReader<defaria_core::world::FluidChanged>,
    mut machines: Query<
        (
            &crate::block_entity::BlockEntity,
            &mut FlowDrive,
            &mut MachineActive,
        ),
        Without<crate::simulation::Frozen>,
    >,
) {
    if machines.is_empty() {
        changes.clear();
        return;
    }
    let mut pulses = bevy::platform::collections::HashSet::new();
    for change in changes
        .read()
        .filter(|c| c.cause == defaria_core::world::FluidCause::Flow)
    {
        for fluid in [change.before, change.after].into_iter().flatten() {
            pulses.insert((change.pos, content.block_of(fluid.kind).id.as_str()));
        }
    }
    for (block, mut drive, mut active) in &mut machines {
        if [IVec3::X, IVec3::Y, IVec3::Z].into_iter().any(|d| {
            pulses.contains(&(block.pos + d, drive.fluid.as_str()))
                || pulses.contains(&(block.pos - d, drive.fluid.as_str()))
        }) {
            drive.remaining = std::time::Duration::from_secs(2);
        } else if !drive.remaining.is_zero() {
            drive.remaining = drive.remaining.saturating_sub(time.delta());
        }
        active.set_if_neq(MachineActive(!drive.remaining.is_zero()));
    }
}

/// The most items one network moves in one tick, however fast its tubes.
pub const MAX_MOVES_PER_TICK: u32 = 64;

pub struct ItemNetworkPlugin;

impl Plugin for ItemNetworkPlugin {
    fn build(&self, app: &mut App) {
        app.add_network_state::<ItemRouting>()
            .init_resource::<ItemRates>()
            .register_block_entity_part::<ItemSource>()
            .register_block_entity_part::<FlowDrive>()
            .add_systems(
                FixedUpdate,
                drive_outputs
                    .after(crate::fluid::run_flow)
                    .before(ItemSystems),
            )
            .register_type::<transit::Carried>()
            .init_resource::<transit::Freed>()
            .add_observer(transit::spawn_saved_carried)
            .add_systems(
                Update,
                (
                    measure_rates.after(NetworkSystems),
                    // While the broken tube's still on its network.
                    transit::spill_broken_tubes.before(NetworkSystems),
                    transit::record_carried.in_set(BeforeChunkSave),
                    transit::despawn_unloaded_carried.after(UnloadChunks),
                ),
            )
            .add_systems(SaveOnExit, transit::record_carried.in_set(BeforeChunkSave))
            .add_systems(
                FixedUpdate,
                (transit::move_carried, move_items, emit_items)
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
    }

    fn split(self, parts: &[Share], _: Share) -> Vec<Self> {
        vec![Self::default(); parts.len()]
    }
}

/// Each item network's rate, in items a second: the throughput of its
/// slowest tube.
#[derive(Resource, Debug, Default)]
pub struct ItemRates(pub HashMap<NetworkId, f32>);

/// Works out the item networks' rates when the networks change.
fn measure_rates(networks: Res<Networks>, content: Res<Content>, mut rates: ResMut<ItemRates>) {
    if !networks.is_changed() {
        return;
    }
    rates.0.clear();
    for (id, network) in networks.iter() {
        if content.networks[network.kind()].solver != Solver::Item {
            continue;
        }
        let rate = network
            .conduits()
            .iter()
            .filter_map(|&pos| content.conduit(networks.state(pos)?))
            .map(|conduit| conduit.throughput)
            .reduce(f32::min);
        if let Some(rate) = rate {
            rates.0.insert(id, rate.max(0.0));
        }
    }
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
    rates: Res<ItemRates>,
    index: Res<BlockEntities>,
    mut routing: ResMut<NetworkMap<ItemRouting>>,
    mut slots: Query<&mut Slots, Without<crate::simulation::Frozen>>,
    carried: Query<&Carried>,
    drives: Query<&FlowDrive>,
    freed: Res<transit::Freed>,
    map: Res<ChunkMap>,
    mut commands: Commands,
) {
    let mut tubes = Tubes {
        content: &content,
        networks: &networks,
        map: &map,
        counts: occupancy(carried.iter()),
        jammed: transit::jammed(carried.iter()),
    };
    let incoming = transit::incoming(&index, carried.iter());
    let mut ids: Vec<NetworkId> = ports.iter().map(|(id, _)| id).collect();
    ids.sort();
    for id in ids {
        let Some(network) = networks.get(id) else {
            continue;
        };
        if content.networks[network.kind()].solver != Solver::Item || network.is_frozen() {
            continue;
        }
        let Some(&rate) = rates.0.get(&id) else {
            continue;
        };
        let state = routing.get_mut(id);
        let step = clock.share((rate as f64 * 1000.0).round() as u64);
        // Saving up no more than a tick and one item, so a network that
        // waited doesn't then move a burst.
        state.credit = (state.credit + step).min(step + 1000);
        let budget = ((state.credit / 1000) as u32).min(MAX_MOVES_PER_TICK);
        if budget == 0 {
            continue;
        }
        let (keys, mut groups, mut endpoints) = gather(&content, ports.on(id), &slots);
        // A port sends only into the room its tube has.
        for endpoint in &mut endpoints {
            if let Some(at) = endpoint.at {
                let stopped = endpoint
                    .machine
                    .is_some_and(|(m, _)| m.flow_drive.is_some())
                    && !drives
                        .get(at.entity)
                        .is_ok_and(|drive| !drive.remaining.is_zero());
                endpoint.room = Some(if stopped { 0 } else { tubes.room(at.tube()) });
            }
        }
        // Room counts what's on its way.
        let mut rooms = groups.clone();
        for (key, room) in keys.iter().zip(&mut rooms) {
            for stack in incoming.get(key).into_iter().flatten() {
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
                // No room to leave, or no way there: it stays.
                let left = groups[giver.group].insert(&content, moved.stack);
                debug_assert!(left.is_none(), "it was just taken out");
                continue;
            };
            *tubes.counts.entry(first).or_default() += 1;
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
        state.credit -= sent * 1000;
        for ((entity, index), group) in keys.into_iter().zip(groups) {
            if let Ok(mut slots) = slots.get_mut(entity)
                && slots.0[index] != group
            {
                slots.0[index] = group;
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
    pub stack: ItemStack,
}

/// Copies the slot groups a network's ports use (each once, however many
/// ports share it), with the ports as [`Endpoint`]s on them.
fn gather<'a>(
    content: &'a Content,
    ports: &[MachinePortRef],
    slots: &Query<&mut Slots, Without<crate::simulation::Frozen>>,
) -> (Vec<(Entity, usize)>, Vec<SlotGroup>, Vec<Endpoint<'a>>) {
    let mut keys: Vec<(Entity, usize)> = Vec::new();
    let mut groups = Vec::new();
    let mut endpoints = Vec::new();
    for port in ports {
        let (Some(entity), Some(index)) = (port.entity, port.slots) else {
            continue;
        };
        let group = match keys.iter().position(|&key| key == (entity, index)) {
            Some(group) => group,
            None => {
                let Some(group) = slots.get(entity).ok().and_then(|s| s.0.get(index)) else {
                    continue;
                };
                keys.push((entity, index));
                groups.push(group.clone());
                groups.len() - 1
            }
        };
        let machine = content.machine(port.state);
        let filter = port
            .filter
            .and_then(|filter| machine.and_then(|machine| machine.filters.get(filter)));
        endpoints.push(Endpoint {
            group,
            role: port.role,
            filter,
            machine: machine.map(|machine| (machine, index)),
            at: Some(PortAt {
                machine: port.pos,
                face: port.face,
                entity,
                group: index,
            }),
            room: None,
        });
    }
    (keys, groups, endpoints)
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
    let mut moves = Vec::new();
    if givers.is_empty() || takers.is_empty() {
        return moves;
    }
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
                let one = ItemStack {
                    count: 1,
                    ..stack.clone()
                };
                if !passes(giver, &one) {
                    continue;
                }
                // Inputs first, then stores.
                for store in [false, true] {
                    for t in 0..takers.len() {
                        let t = (cursor.taker + t) % takers.len();
                        let taker = &endpoints[takers[t]];
                        if (taker.role == PortRole::Store) != store
                            || taker.group == giver.group
                            || (giver.role == PortRole::Store && taker.role == PortRole::Store)
                            || !passes(taker, &one)
                            || taker.machine.is_some_and(|(machine, index)| {
                                !content.slot_group_takes(machine, index, one.item)
                            })
                            || rooms[taker.group].room_for(content, &one) == 0
                        {
                            continue;
                        }
                        let taken = groups[giver.group].take(slot, 1).expect("the slot has one");
                        let left = rooms[taker.group].insert(content, taken.clone());
                        debug_assert!(left.is_none(), "it had room");
                        if let Some(room) = &mut room[givers[g]] {
                            *room -= 1;
                        }
                        moves.push(Move {
                            giver: givers[g],
                            taker: takers[t],
                            stack: taken,
                        });
                        cursor.giver = (g + 1) % givers.len();
                        cursor.taker = (t + 1) % takers.len();
                        continue 'moves;
                    }
                }
            }
        }
        break;
    }
    moves
}

#[cfg(test)]
mod tests;
