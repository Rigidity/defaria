//! Networks: conduits (wires, pipes, tubes) joined into networks of one
//! kind each, kept up to date as blocks change and chunks load and unload.
//! Nothing moves along them here; that's the solvers' (energy, fluid,
//! items), which keep what each network holds with [`NetworkState`].
//!
//! A conduit is a block with a `conduit` (see "Conduits and networks" in
//! `docs/modding.md`). Two conduits are on the same network when their
//! connection properties join them, which happens when they're on the same
//! network kind and group ([`Content::accepts`]). The networks follow those
//! properties, so this runs after the `connections` plugin sets them, in
//! `Update`, for:
//!
//! - every voxel that changed ([`VoxelChanged`]) or had its properties
//!   updated ([`PropertiesUpdated`]), and the six around it;
//! - every conduit in a chunk that just loaded, and those on the faces of
//!   the loaded chunks next to it;
//! - every conduit remembered in a chunk that loaded, against what it
//!   really holds.
//!
//! A chunk that unloads changes nothing: its conduits stay on their
//! networks, remembered ([`remembered`]), and are saved with the world.
//! A network whose conduit is joined on a face into a chunk whose
//! conduits aren't known is frozen ([`Network::is_frozen`]): it may go on
//! out there, so its solver skips it, keeping what it holds, until the
//! chunk loads. See `docs/decisions.md`.

pub mod energy;
mod graph;
mod item;
pub mod last_second;
mod limits;
pub mod remembered;
pub mod routing;
pub mod spans;
mod state;
pub mod tick;

use bevy::prelude::*;

pub use graph::{Network, NetworkChanged, NetworkId, Networks, Port, Share};
pub(crate) use item::transit;
pub use item::{
    Cursor, Endpoint, ItemNetworkPlugin, ItemRouting, ItemSource, ItemSystems, ItemsSent,
    MAX_MOVES_PER_TICK, Unsent, item_rate, route, transit::Carried,
};
pub use limits::{Limits, NetworkLimits};
pub use remembered::{RememberedConduits, SavingFluid};
pub use state::{
    NetworkAppExt, NetworkMap, NetworkState, NetworkStateSystems, divide, divide_by_share,
};
pub use tick::{NetworkClock, NetworkTick, TICK, on_network_tick, per_tick};

use crate::{
    connections::{ConnectionSystems, face_voxel},
    streaming::{BeforeChunkSave, SaveOnExit, SimulatedUntil},
};
use defaria_core::{
    content::{BlockState, Content, Direction},
    save::WorldFiles,
    world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap, PropertiesUpdated, VoxelChanged},
};

/// The networks, their clock and every solver: energy, fluid and items.
pub struct NetworkPlugin;

impl Plugin for NetworkPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            NetworkCorePlugin,
            energy::EnergyPlugin,
            crate::fluid_network::FluidNetworkPlugin,
            ItemNetworkPlugin,
        ));
    }
}

/// The networks and their clock, without the solvers, for tests that add
/// only the solvers they need.
pub struct NetworkCorePlugin;

impl Plugin for NetworkCorePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(tick::NetworkTickPlugin)
            .init_resource::<Networks>()
            .init_resource::<LoadedChunks>()
            .init_resource::<RememberedConduits>()
            .init_resource::<SavingFluid>()
            .init_resource::<WorldFiles>()
            .add_observer(note_loaded_chunk)
            // Once the world's opened (its folder is known).
            .add_systems(PostStartup, remembered::open_conduits)
            .add_systems(Update, remembered::save_conduits.in_set(BeforeChunkSave))
            .add_systems(
                SaveOnExit,
                remembered::save_conduits.in_set(BeforeChunkSave),
            )
            .init_resource::<NetworkLimits>()
            .init_resource::<spans::NewPoles>()
            .init_resource::<spans::SpanEdits>()
            .add_message::<NetworkChanged>()
            .add_systems(
                Update,
                (
                    // While a pole that's gone still has its cables.
                    spans::lower_cables
                        .after(ConnectionSystems)
                        .before(NetworkSystems),
                    spans::string_new_poles.after(NetworkSystems),
                    update_networks
                        .in_set(NetworkSystems)
                        .after(ConnectionSystems),
                    limits::find_limits.after(NetworkSystems),
                ),
            );
    }
}

/// Where the networks are brought up to date: after the connection
/// properties are. Systems that keep something per network run after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetworkSystems;

/// Chunks spawned since [`update_networks`] last ran, noted as they're
/// added: an `Added<Chunk>` query would look at every loaded chunk on
/// every frame.
#[derive(Resource, Debug, Default)]
struct LoadedChunks(Vec<Entity>);

fn note_loaded_chunk(add: On<Add<Chunk>>, mut loaded: ResMut<LoadedChunks>) {
    loaded.0.push(add.entity);
}

/// Re-evaluates the voxels that may have changed a network.
fn update_networks(
    mut edits: MessageReader<VoxelChanged>,
    mut updates: MessageReader<PropertiesUpdated>,
    mut loaded: ResMut<LoadedChunks>,
    mut new_poles: ResMut<spans::NewPoles>,
    mut cables: ResMut<spans::SpanEdits>,
    coords: Query<(&ChunkCoord, Has<SimulatedUntil>)>,
    chunks: Query<&Chunk>,
    map: Res<ChunkMap>,
    content: Res<Content>,
    mut networks: ResMut<Networks>,
    mut remembered: ResMut<RememberedConduits>,
    mut changed: MessageWriter<NetworkChanged>,
) {
    let mut dirty = std::mem::take(&mut remembered.pending);
    let around = |pos: IVec3, dirty: &mut Vec<IVec3>| {
        dirty.push(pos);
        dirty.extend(Direction::ALL.map(|side| pos + side.normal()));
    };
    for edit in edits.read() {
        around(edit.pos, &mut dirty);
    }
    for update in updates.read() {
        around(update.pos, &mut dirty);
    }
    // Chunks that unloaded: their conduits stay, remembered, and nothing
    // about them changes.
    let gone: Vec<IVec3> = if map.is_changed() {
        (networks.chunks())
            .filter(|&coord| map.get(ChunkCoord(coord)).is_none() && !remembered.knows(coord))
            .collect()
    } else {
        Vec::new()
    };
    for coord in gone {
        let conduits = (networks.in_chunk(coord))
            .filter_map(|pos| Some((pos, networks.state(pos)?)))
            .collect();
        remembered.remember(coord, conduits);
    }
    // And a chunk with a block a conduit is joined to (a machine isn't a
    // conduit, so its chunk may have none) is known, so the conduit stays
    // joined.
    if map.is_changed() {
        let mut joined = Vec::new();
        for (_, network) in networks.iter() {
            for port in network.ports() {
                let coord = ChunkCoord::split(port.pos).0;
                if map.get(coord).is_none() && !remembered.knows(coord.0) {
                    joined.push(coord.0);
                }
            }
        }
        for coord in joined {
            remembered.remember(coord, default());
        }
    }
    // Chunks that loaded: their conduits join, and the faces open into
    // them close.
    let last = CHUNK_SIZE as i32 - 1;
    for (coord, saved) in loaded
        .0
        .drain(..)
        .filter_map(|entity| coords.get(entity).ok())
    {
        let Some(chunk) = map.get(*coord).and_then(|entity| chunks.get(entity).ok()) else {
            continue;
        };
        // What was remembered of it is evaluated again, against what it
        // really holds.
        let known = remembered.forget(coord.0);
        let origin = coord.origin();
        for (index, &state) in chunk.voxels().iter().enumerate() {
            if let Some(conduit) = content.conduit(state) {
                let pos = origin + Chunk::position_of(index);
                dirty.push(pos);
                // One that grew with the land is strung as if placed, the
                // first time it's there: a player may have taken its cables
                // down since, which saves nothing of its chunk.
                if !saved && conduit.spans.is_some() && !known.contains(&pos) {
                    new_poles.0.push(pos);
                }
            }
        }
        dirty.extend(known);
        for side in Direction::ALL {
            let next = ChunkCoord(coord.0 + side.normal());
            for a in 0..=last {
                for b in 0..=last {
                    let pos = next.origin() + face_voxel(side.opposite(), a, b, last);
                    if networks.has(pos) {
                        dirty.push(pos);
                    }
                }
            }
        }
    }
    let cables = cables.take();
    if dirty.is_empty() && cables.is_empty() {
        return;
    }
    let world = |pos: IVec3| -> Option<BlockState> {
        let (coord, local) = ChunkCoord::split(pos);
        match map.get(coord) {
            Some(entity) => Some(chunks.get(entity).ok()?.at(local)),
            None => remembered.block(pos),
        }
    };
    // Most voxels that change aren't conduits, or leave them as they were:
    // only a real change marks the networks changed, for the indexes built
    // from them.
    let revision = networks.revision();
    let changes = networks
        .bypass_change_detection()
        .update(dirty, cables, &content, world);
    if networks.revision() != revision {
        networks.set_changed();
    }
    changed.write_batch(changes);
}

/// The `network` line headless scripts print for the conduit at `pos`.
/// `role` names what a port does on its network, if it's a machine's.
pub fn describe(
    networks: &Networks,
    remembered: &RememberedConduits,
    content: &Content,
    pos: IVec3,
    role: impl Fn(NetworkId, Port) -> Option<defaria_core::content::PortRole>,
) -> String {
    let at = format!("{} {} {}", pos.x, pos.y, pos.z);
    let Some(id) = networks.at(pos) else {
        return format!("network at {at}: none");
    };
    let network = networks.get(id).expect("a conduit's network exists");
    let kind = &content.networks[network.kind()];
    let chunks = network.chunks().count();
    let away = (network.conduits().iter())
        .filter(|&&pos| remembered.has(pos))
        .count();
    let mut line = format!(
        "network at {at}: #{} {} ({:?}), {} conduit{}{}, {} chunk{}, capacity {}",
        id.0,
        kind.id,
        kind.solver,
        network.conduits().len(),
        if network.conduits().len() == 1 {
            ""
        } else {
            "s"
        },
        if away > 0 {
            format!(" ({away} remembered)")
        } else {
            String::new()
        },
        chunks,
        if chunks == 1 { "" } else { "s" },
        network.capacity(),
    );
    if network.is_frozen() {
        line += &format!(
            ", frozen ({} open face{})",
            network.open_faces(),
            if network.open_faces() == 1 { "" } else { "s" }
        );
    } else {
        line += ", running";
    }
    let mut ports: Vec<&Port> = network.ports().iter().collect();
    ports.sort_by_key(|port| (port.pos.to_array(), port.face as u8));
    if ports.is_empty() {
        line += ", no ports";
    } else {
        let names: Vec<String> = ports
            .iter()
            .map(|port| {
                let mut name = format!(
                    "{} {} {} {}",
                    port.pos.x,
                    port.pos.y,
                    port.pos.z,
                    port.face.name()
                );
                if let Some(role) = role(id, **port) {
                    name += &format!(" ({})", role.name());
                }
                name
            })
            .collect();
        line += &format!(", ports: {}", names.join(", "));
    }
    line
}

#[cfg(test)]
mod tests;
