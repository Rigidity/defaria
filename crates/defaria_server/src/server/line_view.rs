//! Shows each player who holds a wrench, or a conduit to build with, the
//! lines on what they look at ([`LineView`]): which way things go along
//! them, where they're full or stuck, and the ports of the machines on
//! them. It stays a moment after they look away, so they can follow a line.
//!
//! Which way: along a power line, the way the last second's energy went;
//! along pipes and tubes, from what gives to what takes, by their ports.

use std::sync::{Arc, Mutex, PoisonError};

use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use super::{Connection, SendSystems};
use crate::{
    block_entity::BlockEntities,
    fluid_network::FluidMoved,
    machine::{MachinePortRef, MachinePorts, Ports},
    network::{
        Carried, ItemsSent, Network, NetworkClock, NetworkId, NetworkLimits, Networks,
        energy::EnergyReport,
        item_rate,
        routing::{Ends, Flows, Layout, Layouts, WORK, flows},
    },
};
use defaria_core::{
    block_edit::crosshair_target,
    content::{Content, FULL_FLUID, Solver},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    line_view::{Line, LinePort, LineRun, LineView, shows_lines, turns},
    net::ServerMessage,
    player::Eyes,
    world::Voxels,
};

/// The least time between what a player's shown, in seconds.
const BETWEEN: f32 = 0.25;
/// How long a line stays shown once the player looks at none, in seconds.
const LINGERS: f32 = 3.0;
/// How far from what the player looks at lines are shown, in blocks, and
/// how many rows of conduits at most, nearest first.
const FAR: i32 = 48;
const MOST_RUNS: usize = 256;
/// How many turns and ends of rows one view has at most.
const MOST_POINTS: usize = 4096;
/// How many machines' ports one has at most, nearest first.
const MOST_PORTS: usize = 512;
/// How many network ticks what goes along a line is gone by for, by every
/// player who looks at it, before it's worked out again.
const KEPT: u64 = 5;
/// How much of what a line can carry counts as full.
const NEARLY: f64 = 0.95;

pub struct LineViewPlugin;

impl Plugin for LineViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Seen>()
            .register_required_components::<Connection, Shown>()
            .add_systems(Last, show_lines.in_set(SendSystems));
    }
}

/// What a player was last shown.
#[derive(Component, Debug, Default)]
struct Shown {
    /// What they looked at, and for how long more it's shown.
    at: Option<(IVec3, f32)>,
    said: Option<LineView>,
    wait: f32,
}

fn show_lines(
    time: Res<Time>,
    lines: Lines,
    voxels: Voxels,
    mut players: Query<(
        Eyes,
        &mut Connection,
        &mut Shown,
        &Hotbar,
        &ActiveSlot,
        &Inventory,
        &GameMode,
    )>,
) {
    for (eyes, mut connection, mut shown, hotbar, active, inventory, mode) in &mut players {
        shown.wait -= time.delta_secs();
        if let Some((_, left)) = &mut shown.at {
            *left -= time.delta_secs();
        }
        if shown.wait > 0.0 {
            continue;
        }
        shown.wait = BETWEEN;
        let content = &lines.content;
        if shows_lines(content, hotbar, *active, inventory, *mode) {
            let hit = crosshair_target(&eyes.transform(), content, &voxels);
            if let Some(hit) = hit.filter(|hit| lines.has(hit.block)) {
                shown.at = Some((hit.block, LINGERS));
            }
            shown.at = shown.at.filter(|(_, left)| *left > 0.0);
        } else {
            shown.at = None;
        }
        let says = shown.at.and_then(|(pos, _)| lines.view(pos));
        if says != shown.said {
            shown.said.clone_from(&says);
            connection.send(ServerMessage::LineView(says));
        }
    }
}

/// What went along the lines that players have looked at lately, so that
/// working it out is done once however many look, or how fast they look
/// around: behind a lock, as [`Layouts`] is.
#[derive(Resource, Debug, Default)]
struct Seen(Mutex<SeenFlows>);

#[derive(Debug, Default)]
struct SeenFlows {
    /// The networks' revision they're of.
    revision: u64,
    /// Each with the network tick it was worked out on.
    flows: HashMap<NetworkId, (u64, Arc<Flows>)>,
}

/// How much more a view has room for.
struct Left {
    runs: usize,
    points: usize,
}

/// The parts of a row of conduits that are near `pos`, each with the ones
/// it leaves by: a long row that only passes by isn't all sent.
fn parts_near(path: &[IVec3], pos: IVec3) -> impl Iterator<Item = &[IVec3]> {
    let near = move |at: &IVec3| (*at - pos).abs().max_element() <= FAR;
    path.chunk_by(move |a, b| near(a) || near(b))
        .filter(|part| part.len() > 1)
}

/// What's known of lines and which way things go along them.
#[derive(SystemParam)]
pub(crate) struct Lines<'w, 's> {
    content: Res<'w, Content>,
    networks: Res<'w, Networks>,
    layouts: Res<'w, Layouts>,
    seen: Res<'w, Seen>,
    clock: Res<'w, NetworkClock>,
    limits: Res<'w, NetworkLimits>,
    energy: Res<'w, EnergyReport>,
    fluid: Res<'w, FluidMoved>,
    items: Res<'w, ItemsSent>,
    entities: Res<'w, BlockEntities>,
    ports: Res<'w, MachinePorts>,
    machines: Query<'w, 's, &'static Ports>,
    carried: Query<'w, 's, &'static Carried>,
}

impl Lines<'_, '_> {
    fn has(&self, pos: IVec3) -> bool {
        self.networks.has(pos)
            || (self.entities.get(pos)).is_some_and(|machine| self.machines.contains(machine))
    }

    /// The joules that went through the wire at `pos` of the power line
    /// `id` in the last second.
    pub(crate) fn through(&self, id: NetworkId, pos: IVec3) -> Option<u64> {
        let layout = self.layouts.get(&self.networks, &self.content, id)?;
        Some(layout.through(&self.flows(id, &layout), pos))
    }

    /// What goes along each part of network `id`: what went, of energy, and
    /// of items and fluids just which way.
    fn flows(&self, id: NetworkId, layout: &Layout) -> Arc<Flows> {
        let mut seen = self.seen.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.revision != self.networks.revision() {
            seen.revision = self.networks.revision();
            seen.flows.clear();
        }
        let now = self.clock.ticks;
        if let Some((at, flows)) = seen.flows.get(&id)
            && now < at + KEPT
        {
            return flows.clone();
        }
        let kind = self.networks.get(id).map(Network::kind);
        let flows = Arc::new(match kind.map(|kind| self.content.networks[kind].solver) {
            Some(Solver::Energy) => {
                let (gave, took) = self.energy_ends(id, layout);
                flows(layout, &gave, &took, |watts| watts, WORK)
            }
            // (Only which way, so as if they pass on anything.)
            Some(Solver::Fluid | Solver::Item) => {
                let (gave, took) = self.even_ends(id, layout);
                flows(layout, &gave, &took, |_| u64::MAX, WORK)
            }
            None => Flows::default(),
        });
        seen.flows.insert(id, (now, flows.clone()));
        flows
    }

    /// What each machine on the power line `id` gave and took in the last
    /// second.
    fn energy_ends(&self, id: NetworkId, layout: &Layout) -> (Ends, Ends) {
        let (mut gave, mut took) = (Ends::new(), Ends::new());
        let Some(report) = self.energy.networks.get(&id) else {
            return (gave, took);
        };
        let ports = self.ports.on(id);
        let gives = layout.joints_of(ports.iter().filter(|port| port.role.gives()));
        let takes = layout.joints_of(ports.iter().filter(|port| port.role.takes()));
        for (pos, moved) in report.machines(self.clock.ticks) {
            for (amount, at, ends) in [
                (moved.given, &gives, &mut gave),
                (moved.got, &takes, &mut took),
            ] {
                if let Some(at) = at.get(&pos).filter(|_| amount > 0) {
                    ends.push((at.clone(), amount));
                }
            }
        }
        (gave, took)
    }

    /// As much from each machine that gives as to each that takes: a store
    /// takes where anything else gives, and gives where nothing does.
    fn even_ends(&self, id: NetworkId, layout: &Layout) -> (Ends, Ends) {
        let ports = self.ports.on(id);
        let outputs = (ports.iter()).any(|port| port.role.gives() && !port.role.takes());
        let gives = |port: &MachinePortRef| port.role.gives() && !(outputs && port.role.takes());
        let takes = |port: &MachinePortRef| port.role.takes() && !gives(port);
        let machines = |which: &dyn Fn(&MachinePortRef) -> bool| {
            let joints = layout.joints_of(ports.iter().filter(|port| which(port)));
            let mut machines: Vec<(IVec3, Vec<usize>)> = joints.into_iter().collect();
            machines.sort_unstable_by_key(|(pos, _)| pos.to_array());
            machines
        };
        let (givers, takers) = (machines(&gives), machines(&takes));
        let (give, take) = (takers.len() as u64, givers.len() as u64);
        let ends = |machines: Vec<(IVec3, Vec<usize>)>, each: u64| {
            machines.into_iter().map(|(_, at)| (at, each)).collect()
        };
        (ends(givers, give), ends(takers, take))
    }

    /// The lines on the block at `pos`.
    fn view(&self, pos: IVec3) -> Option<LineView> {
        let own = (self.entities.get(pos)).and_then(|machine| self.machines.get(machine).ok());
        let mut ids: Vec<NetworkId> = (self.networks.at(pos).into_iter())
            .chain(
                own.iter()
                    .flat_map(|ports| ports.0.iter().filter_map(|port| port.network)),
            )
            .collect();
        ids.sort();
        ids.dedup();
        let near = |at: IVec3| (at - pos).abs().max_element() <= FAR;
        let mut view = LineView::default();
        let mut left = Left {
            runs: MOST_RUNS,
            points: MOST_POINTS,
        };
        for id in ids {
            let Some(line) = self.line(id, pos, &mut left) else {
                continue;
            };
            view.ports.extend(
                (self.ports.on(id).iter())
                    .filter(|port| near(port.pos))
                    .map(|port| LinePort {
                        pos: port.pos,
                        face: port.face,
                        network: line.network,
                        role: port.role,
                        joined: true,
                    }),
            );
            view.lines.push(line);
        }
        let shown: HashSet<_> = (view.ports.iter())
            .map(|port| (port.pos, port.face as u8, port.network))
            .collect();
        for port in own.iter().flat_map(|ports| &ports.0) {
            let Some(network) = self.content.network(&port.kind) else {
                continue;
            };
            if self.content.networks[network].color.is_none() {
                continue;
            }
            if !shown.contains(&(pos, port.face as u8, network)) {
                view.ports.push(LinePort {
                    pos,
                    face: port.face,
                    network,
                    role: port.role,
                    joined: port.network.is_some(),
                });
            }
        }
        if view.ports.len() > MOST_PORTS {
            let from = |port: &LinePort| (port.pos.distance_squared(pos), port.pos.to_array());
            view.ports.sort_by_key(from);
            view.ports.truncate(MOST_PORTS);
        }
        (view != LineView::default()).then_some(view)
    }

    /// Network `id` as seen from `pos`, with at most what's `left`, which it
    /// uses up.
    fn line(&self, id: NetworkId, pos: IVec3, left: &mut Left) -> Option<Line> {
        let network = self.networks.get(id)?;
        // Only those whose mod says how they're marked.
        self.content.networks[network.kind()].color?;
        let layout = self.layouts.get(&self.networks, &self.content, id)?;
        let limits = self.limits.0.get(&id)?;
        let solver = self.content.networks[network.kind()].solver;
        // (What holds it back, and whether that matters.)
        let slowest = |moved: f64, limit: f64| match moved > 0.0 && moved >= limit * NEARLY {
            true => limits
                .nearest_slowest(&self.networks, pos)
                .map(|(at, _)| at)
                .into_iter()
                .collect(),
            false => Vec::new(),
        };
        let (moving, mut trouble) = match solver {
            Solver::Energy => {
                let report = self.energy.networks.get(&id);
                (
                    report.is_some_and(|report| report.carried() > 0),
                    report.map_or(Vec::new(), |report| report.held_back_at().to_vec()),
                )
            }
            Solver::Fluid => {
                let moved = self.fluid.total(id, limits, self.clock.ticks).moved();
                let limit = limits.a_second(FULL_FLUID.into());
                (moved > 0, slowest(moved as f64, limit as f64))
            }
            Solver::Item => {
                let sent = self.items.total(id, limits, self.clock.ticks);
                let stuck = (self.carried.iter())
                    .filter(|item| item.to.is_none() && self.networks.at(item.tube) == Some(id))
                    .map(|item| item.tube);
                let mut trouble = slowest(f64::from(sent), item_rate(limits).into());
                trouble.extend(stuck);
                (sent > 0, trouble)
            }
        };
        let moving = moving && !network.is_frozen();
        trouble.retain(|at| (at - pos).abs().max_element() <= FAR);
        trouble.sort_by_key(|at| (at.distance_squared(pos), at.to_array()));
        trouble.dedup();
        trouble.truncate(MOST_RUNS);
        let flows = self.flows(id, &layout);
        let mut runs: Vec<(i32, usize)> = (layout.runs.iter().enumerate())
            .filter_map(|(i, run)| {
                let ends = run.ends.map(|end| layout.joints[end].pos);
                let apart = (ends.iter().chain(&run.between))
                    .map(|at| (at - pos).abs().max_element())
                    .min()?;
                (apart <= FAR).then_some((apart, i))
            })
            .collect();
        runs.sort_unstable();
        let mut shown: Vec<(usize, LineRun)> = Vec::new();
        for (_, i) in runs {
            let run = &layout.runs[i];
            let [from, to] = run.ends.map(|end| layout.joints[end].pos);
            let path: Vec<IVec3> = std::iter::once(from)
                .chain(run.between.iter().copied())
                .chain([to])
                .collect();
            for part in parts_near(&path, pos) {
                let path = turns(part);
                if left.runs == 0 || left.points < path.len() {
                    break;
                }
                left.runs -= 1;
                left.points -= path.len();
                let way = flows.runs[i].signum() as i8;
                shown.push((i, LineRun { path, way }));
            }
        }
        // By where they are, so nothing's sent again as the player looks
        // along them.
        shown.sort_by_key(|&(i, _)| i);
        let runs = shown.into_iter().map(|(_, run)| run).collect();
        Some(Line {
            network: network.kind(),
            runs,
            moving,
            trouble,
        })
    }
}

#[cfg(test)]
mod tests;
