//! Ships on launch pads: using a pad's controls (right click, without
//! Shift) opens the ship's screen on the player's client, which is sent
//! what the ship adds up to (a [`ShipReport`]) as it changes.
//!
//! `defaria_core::ship` finds the ship; this weighs what's in it, which
//! only the server knows: its machines' slots and tanks, the items put down
//! in it, and what its travellers carry. Launch and touchdown run between
//! the planets’ frames.

pub mod flight;
mod landing;
pub use landing::Site;

use bevy::{math::DVec3, platform::collections::HashSet, prelude::*};

use crate::{
    block_entity::BlockEntities,
    crafting::CraftingQueue,
    fluid_network::FluidNet,
    laid_item::LaidItem,
    network::{Carried, NetworkMap, Networks},
    server::{Connection, SendSystems},
};
use defaria_core::{
    content::{BlockState, Content, FULL_FLUID},
    inventory::Inventory,
    machine::{Slots, Tanks},
    net::ServerMessage,
    physics::{Aabb, Body},
    player::{Player, SIZE},
    ship::{Problem, ShipReport, ShipStats, find},
    use_action::{UseAction, UseStep},
    world::Voxels,
    worn::Worn,
};

/// Seconds between one look at a ship whose screen is open and the next.
const EVERY: f64 = 0.25;

pub struct ShipPlugin;

impl Plugin for ShipPlugin {
    fn build(&self, app: &mut App) {
        flight::plugin(app);
        app.add_systems(Update, open_ship_screens.in_set(UseStep::Screen))
            .add_systems(Last, send_ship_reports.before(SendSystems));
    }
}

/// The ship screen a client has open.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpenShip {
    /// The controls it was opened on.
    pub(crate) pos: IVec3,
    last: Option<ShipReport>,
}

fn open_ship_screens(
    content: Res<Content>,
    voxels: Voxels,
    mut players: Query<(&mut UseAction, &mut Connection)>,
) {
    for (mut action, mut connection) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let Some(hit) = using.target.filter(|_| !using.sneak) else {
            continue;
        };
        let Some(state) = voxels.get(hit.block) else {
            continue;
        };
        if !content.is_launch_control(state) {
            continue;
        }
        // Used: nothing is placed against it.
        action.claim();
        if (connection.ship.as_ref()).is_some_and(|open| open.pos == hit.block) {
            continue;
        }
        connection.close_machine();
        connection.ship = Some(OpenShip {
            pos: hit.block,
            last: None,
        });
        connection.send(ServerMessage::OpenScreen {
            side: None,
            pos: hit.block,
            state,
        });
    }
}

fn send_ship_reports(
    time: Res<Time>,
    content: Res<Content>,
    ships: Ships,
    mut connections: Query<(Entity, &mut Connection)>,
) {
    for (player, mut connection) in &mut connections {
        let now = time.elapsed_secs_f64();
        let Connection { ship, ship_due, .. } = connection.bypass_change_detection();
        let Some(open) = ship.as_mut().filter(|_| now >= *ship_due) else {
            continue;
        };
        *ship_due = now + EVERY;
        let pos = open.pos;
        if !(ships.voxels.get(pos)).is_some_and(|state| content.is_launch_control(state)) {
            connection.ship = None;
            connection.send(ServerMessage::CloseScreen);
            continue;
        }
        let report = ships.report(&content, pos, player);
        if open.last.as_ref() != Some(&report) {
            open.last = Some(report.clone());
            connection.send(ServerMessage::Ship(report));
        }
    }
}

/// What adding up a ship reads.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Ships<'w, 's> {
    voxels: Voxels<'w, 's>,
    entities: Res<'w, BlockEntities>,
    held: Query<
        'w,
        's,
        (
            Option<&'static Slots>,
            Option<&'static Tanks>,
            Option<&'static LaidItem>,
        ),
    >,
    players: Query<
        'w,
        's,
        (
            Entity,
            &'static Body,
            &'static Inventory,
            &'static Worn,
            Option<&'static CraftingQueue>,
        ),
        With<Player>,
    >,
    carried: Query<'w, 's, &'static Carried>,
    networks: Option<Res<'w, Networks>>,
    pools: Option<Res<'w, NetworkMap<FluidNet>>>,
}

impl Ships<'_, '_> {
    /// The ship on the pad at `pos`, or whose controls are there, if `pilot`
    /// and whoever is in its cabin flew it.
    pub fn report(&self, content: &Content, pos: IVec3, pilot: Entity) -> ShipReport {
        let layout = find(content, pos, |pos| self.voxels.get(pos));
        self.weigh(content, &layout, pilot).0
    }

    /// The report and the nearest free place to board the pilot. Check
    /// both together so the controls and launch agree on standing room.
    fn weigh(
        &self,
        content: &Content,
        layout: &defaria_core::ship::Layout,
        pilot: Entity,
    ) -> (ShipReport, Option<DVec3>) {
        let mut problems = layout.problems.clone();
        if layout.blocks.is_empty() {
            return (
                ShipReport {
                    problems,
                    ..default()
                },
                None,
            );
        }

        let mut stats = ShipStats {
            blocks: layout.blocks.len() as u32,
            loose: layout.loose,
            ..default()
        };
        let mut fuels: Vec<&str> = Vec::new();
        let mut burn = 0.0;
        for &pos in &layout.blocks {
            // Both halves of a voxel of two.
            let block = self.voxels.block(pos);
            for &state in block.iter().flat_map(|block| block.parts()) {
                stats.hull += content.state(state).weight;
                let Some(part) = content.ship_part(state) else {
                    continue;
                };
                stats.life_support = stats.life_support.saturating_add(part.life_support);
                if let Some(thruster) = &part.thruster {
                    stats.lift += thruster.lift;
                    burn += thruster.burn * thruster.lift;
                    for fuel in &thruster.fuel {
                        if !fuels.contains(&fuel.as_str()) {
                            fuels.push(fuel);
                        }
                    }
                }
            }
        }
        if stats.lift > 0.0 {
            stats.burn = burn / stats.lift;
        }

        let blocks = |amount: u64| amount as f32 / f32::from(FULL_FLUID);
        let mut fuel_weight = 0.0;
        for &pos in &layout.blocks {
            let Some((slots, tanks, laid)) =
                (self.entities.get(pos)).and_then(|entity| self.held.get(entity).ok())
            else {
                continue;
            };
            let stacks = (slots.iter().flat_map(|slots| &slots.0))
                .flat_map(|group| group.slots.iter().flatten())
                .chain(laid.and_then(|laid| laid.stack.as_ref()));
            stats.cargo += stacks.map(|stack| stack.weight(content)).sum::<f32>();
            for tank in tanks.iter().flat_map(|tanks| &tanks.0) {
                if let Some(fluid) = &tank.fluid {
                    let weight = blocks(tank.amount) * content.fluid_weight(fluid);
                    stats.cargo += weight;
                    if fuels.contains(&fluid.as_str()) {
                        stats.fuel += blocks(tank.amount);
                        fuel_weight += weight;
                    }
                }
                if fuels.iter().any(|fuel| tank.takes(fuel)) {
                    stats.fuel_room += blocks(tank.room());
                }
            }
        }
        stats.fuel_weight = match stats.fuel > 0.0 {
            true => fuel_weight / stats.fuel,
            false => fuels.first().map_or(0.0, |fuel| content.fluid_weight(fuel)),
        };

        let aboard: HashSet<_> = layout.blocks.iter().copied().collect();
        for item in &self.carried {
            if aboard.contains(&item.tube) {
                stats.cargo += item.stack.weight(content);
            }
        }
        if let (Some(networks), Some(pools)) = (&self.networks, &self.pools) {
            let mut counted = HashSet::new();
            for pos in &layout.blocks {
                if let Some(id) = networks.at(*pos)
                    && counted.insert(id)
                    && let Some(pool) = pools.get(id)
                {
                    for held in &pool.held {
                        stats.cargo += blocks(held.amount) * content.fluid_weight(&held.fluid);
                    }
                }
            }
        }
        let mut taken = Vec::new();
        for (entity, body, inventory, worn, crafting) in &self.players {
            // A little up, so standing on a floor isn't being in it.
            let feet = (body.position + DVec3::Y * 0.01).floor().as_ivec3();
            if entity == pilot || layout.cabin.contains(&feet) {
                if entity != pilot {
                    taken.push(Aabb::standing(body.position, SIZE));
                }
                stats.travellers += 1;
                stats.carried += inventory.weight(content) + worn.weight(content);
                if let Some(queue) = crafting {
                    for (item, count) in queue.refund() {
                        stats.carried +=
                            defaria_core::inventory::ItemStack::new(item, count).weight(content);
                    }
                }
            }
        }

        let pilot_feet = layout
            .cabin
            .iter()
            .filter(|&&p| {
                [p, p + IVec3::Y]
                    .into_iter()
                    .all(|q| self.voxels.get_with_fluid(q) == Some((BlockState::AIR, None)))
                    && self
                        .voxels
                        .get(p - IVec3::Y)
                        .is_some_and(|s| !content.state(s).collision.is_empty())
            })
            .map(|&p| p.as_dvec3() + DVec3::new(0.5, 0., 0.5))
            .filter(|&p| !taken.iter().any(|b| b.intersects(&Aabb::standing(p, SIZE))))
            .min_by_key(|p| p.floor().as_ivec3().distance_squared(layout.blocks[0]));
        if !layout.cabin.is_empty() && pilot_feet.is_none() {
            problems.push(Problem::NoStandingRoom);
        }
        let gravity = content.gravity() as f32;
        problems.extend(stats.problems(gravity));
        (
            ShipReport {
                problems,
                stats: Some(stats),
                fuels: fuels.into_iter().map(str::to_owned).collect(),
            },
            pilot_feet,
        )
    }
}

#[cfg(test)]
mod tests;
