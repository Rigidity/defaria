//! Which machine ports each network is joined to, and what they do: the
//! index the energy, fluid and item solvers iterate.
//!
//! A network keeps the machine faces its conduits are joined to
//! ([`Network::ports`](crate::network::Network::ports)). This adds what
//! each one is: its role, its tank or slot group, and the machine's block
//! entity, in a list per network, sorted by position and face so solvers
//! run in the same order every time.

use bevy::{platform::collections::HashMap, prelude::*};

use std::collections::BTreeMap;

use crate::{
    block_entity::{BlockEntities, BlockEntity},
    network::{NetworkId, Networks, Port},
};
use defaria_core::block_entity::{BlockEntityPart, Value};
use defaria_core::machine::sides::Sides;
use defaria_core::{
    content::{BlockState, Content, Direction, ItemFilter, Machine, PortRole},
    world::{Chunk, ChunkCoord, ChunkMap},
};

/// A machine port on a network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachinePortRef {
    /// The machine's voxel.
    pub pos: IVec3,
    /// Its face the network's conduit is joined to.
    pub face: Direction,
    pub role: PortRole,
    /// Whether this joined face differs from the mod's layout, recorded
    /// with its role so both describe the same simulation tick.
    pub customized: bool,
    /// For a fluid port, its tank, an index into the machine's
    /// [`Tanks`](super::Tanks).
    pub tank: Option<usize>,
    /// For an item port, its slot group, an index into the machine's
    /// [`Slots`](super::Slots).
    pub slots: Option<usize>,
    /// For an item port with a filter, an index into the machine's
    /// [`Machine::filters`](defaria_core::content::Machine::filters).
    pub filter: Option<usize>,
    /// The machine's voxel's state, for its
    /// [`Machine`](defaria_core::content::Machine).
    pub state: BlockState,
    /// The machine's block entity, with its buffer, tanks and slots.
    /// `None` only for the frame it's placed on, before it's made.
    pub entity: Option<Entity>,
}

impl MachinePortRef {
    /// Its filter, if it has one: what may go through it.
    pub fn item_filter<'a>(&self, content: &'a Content) -> Option<&'a ItemFilter> {
        content.machine(self.state)?.filters.get(self.filter?)
    }
}

/// The machine ports on each network, with their roles.
#[derive(Resource, Debug, Default, PartialEq)]
pub struct MachinePorts {
    by_network: HashMap<NetworkId, Vec<MachinePortRef>>,
}

impl MachinePorts {
    /// The machine ports on network `id`, sorted by position and face.
    pub fn on(&self, id: NetworkId) -> &[MachinePortRef] {
        self.by_network.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Every network with machine ports, and its ports.
    pub fn iter(&self) -> impl Iterator<Item = (NetworkId, &[MachinePortRef])> {
        self.by_network
            .iter()
            .map(|(&id, ports)| (id, ports.as_slice()))
    }

    /// The role of the port `port` on network `id`, if it's a machine's.
    pub fn role(&self, id: NetworkId, port: Port) -> Option<PortRole> {
        self.on(id)
            .iter()
            .find(|p| p.pos == port.pos && p.face == port.face)
            .map(|p| p.role)
    }

    /// Builds the index from the networks, the world and the block
    /// entities.
    fn build<'a>(
        networks: &Networks,
        content: &Content,
        world: impl Fn(IVec3) -> Option<BlockState>,
        entity: impl Fn(IVec3) -> Option<Entity>,
        settings: impl Fn(Entity) -> Option<&'a Sides>,
    ) -> Self {
        let mut by_network = HashMap::new();
        for (id, network) in networks.iter() {
            let mut ports: Vec<MachinePortRef> = network
                .ports()
                .iter()
                .filter_map(|port| {
                    let state = world(port.pos)?;
                    let machine = content.machine(state)?;
                    let entity = entity(port.pos);
                    let found = match entity.and_then(&settings) {
                        Some(sides) => sides.port(machine, network.kind(), port.face)?,
                        None => *machine.port(network.kind(), port.face)?,
                    };
                    Some(MachinePortRef {
                        pos: port.pos,
                        face: port.face,
                        role: found.role,
                        customized: machine.port(network.kind(), port.face) != Some(&found),
                        tank: found.tank,
                        slots: found.slots,
                        filter: found.filter,
                        state,
                        entity,
                    })
                })
                .collect();
            if ports.is_empty() {
                continue;
            }
            ports.sort_by_key(|port| (port.pos.to_array(), port.face as u8));
            by_network.insert(id, ports);
        }
        Self { by_network }
    }
}

/// Rebuilds [`MachinePorts`] when the networks, the block entities or a
/// machine's ports (as it's turned in place) change, and writes each
/// machine's networks into its [`Ports`].
pub(crate) fn index_ports(
    networks: Res<Networks>,
    entities: Res<BlockEntities>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    mut index: ResMut<MachinePorts>,
    mut machines: Query<(&BlockEntity, &mut Ports)>,
    settings: Query<&Sides>,
    changed: Query<(Entity, &BlockEntity, &Sides), Changed<Sides>>,
) {
    let turned = machines.iter_mut().any(|(_, ports)| ports.is_changed());
    if !networks.is_changed() && !entities.is_changed() && !turned && changed.is_empty() {
        return;
    }
    let world = |pos: IVec3| -> Option<BlockState> {
        let (coord, local) = ChunkCoord::split(pos);
        Some(chunks.get(map.get(coord)?).ok()?.at(local))
    };
    for (entity, block, sides) in &changed {
        if let Some(machine) = world(block.pos).and_then(|state| content.machine(state))
            && let Ok((_, mut ports)) = machines.get_mut(entity)
        {
            ports.follow(machine, &content, Some(sides));
        }
    }
    // (Most block entities that come and go, as chunks load, are on no
    // network: only a real change marks the index changed.)
    index.set_if_neq(MachinePorts::build(
        &networks,
        &content,
        world,
        |pos| entities.get(pos),
        |entity| settings.get(entity).ok(),
    ));
    for (entity, mut ports) in &mut machines {
        let networks_now: Vec<Option<NetworkId>> = ports
            .0
            .iter()
            .map(|link| {
                let next = entity.pos + link.face.normal();
                let id = networks.at(next)?;
                let network = networks.get(id)?;
                let port = Port {
                    pos: entity.pos,
                    face: link.face,
                };
                (content.networks[network.kind()].id == link.kind
                    && network.ports().contains(&port))
                .then_some(id)
            })
            .collect();
        let same = ports
            .0
            .iter()
            .zip(&networks_now)
            .all(|(link, now)| link.network == *now);
        if !same {
            for (link, now) in ports.0.iter_mut().zip(networks_now) {
                link.network = now;
            }
        }
    }
}

/// A machine's ports: its faces that conduits join, and the network each
/// is on now. Worked out from the voxel's state, so not saved; kept up to
/// date as the state and the networks change.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(Component)]
pub struct Ports(pub Vec<PortLink>);

/// One of a machine's ports.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct PortLink {
    /// The side it's on, in the world.
    pub face: Direction,
    /// Where this port was declared, even if copied to another face.
    pub source: Direction,
    /// The network kind's id, such as `defaria:electric`.
    pub kind: String,
    pub role: PortRole,
    /// For a fluid port, its tank: an index into [`Tanks`].
    pub tank: Option<usize>,
    /// For an item port, its slot group: an index into [`Slots`].
    pub slots: Option<usize>,
    /// The network of the conduit joined to it, if one is.
    pub network: Option<NetworkId>,
}

impl Ports {
    fn of(machine: &Machine, content: &Content, sides: Option<&Sides>) -> Self {
        let ports = sides.map(|s| s.ports(machine));
        Self(
            ports
                .as_ref()
                .unwrap_or(&machine.ports)
                .iter()
                .map(|port| PortLink {
                    face: port.face,
                    source: sides.map_or(port.face, |s| s.original_face(machine, port)),
                    kind: content.networks[port.network].id.clone(),
                    role: port.role,
                    tank: port.tank,
                    slots: port.slots,
                    network: None,
                })
                .collect(),
        )
    }

    /// Takes the faces and roles of `machine`, keeping each port's network
    /// where its face and kind are the same.
    pub fn follow(&mut self, machine: &Machine, content: &Content, sides: Option<&Sides>) {
        let mut new = Self::of(machine, content, sides);
        for link in &mut new.0 {
            link.network = self
                .0
                .iter()
                .find(|old| old.face == link.face && old.kind == link.kind)
                .and_then(|old| old.network);
        }
        *self = new;
    }

    /// The port on `face` of network kind `kind`, if there's one.
    pub fn get(&self, face: Direction, kind: &str) -> Option<&PortLink> {
        self.0
            .iter()
            .find(|link| link.face == face && link.kind == kind)
    }
}

impl BlockEntityPart for Ports {
    const KEY: &'static str = "ports";
    const SAVED: bool = false;

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let machine = content.machine(state)?;
        (!machine.ports.is_empty()).then(|| Self::of(machine, content, None))
    }

    fn save(&self, _: &Content) -> Value {
        Value::Table(BTreeMap::new())
    }

    fn load(_: &Value, _: u32, state: BlockState, content: &Content) -> Option<Self> {
        Self::new(state, content)
    }
}
