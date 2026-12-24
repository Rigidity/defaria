//! Ships on launch pads: using a pad or a seat over one (right click,
//! without Shift) opens the ship's screen on the player's client, which is
//! sent what the ship adds up to (a [`ShipReport`]) as it changes.
//!
//! `defaria_core::ship` finds the ship; this weighs what's in it, which
//! only the server knows: its machines' slots and tanks, and what its
//! travellers carry. Nothing launches yet.
//!
//! Not weighed: the items in tubes and the fluid in pipes.

use bevy::prelude::*;

use crate::{
    block_entity::BlockEntities,
    server::{Connection, SendSystems},
};
use defaria_core::{
    content::{Content, FULL_FLUID},
    inventory::Inventory,
    machine::{Slots, Tanks},
    net::ServerMessage,
    physics::Body,
    player::Player,
    ship::{ShipReport, ShipStats, find},
    use_action::{UseAction, UseStep},
    world::Voxels,
};

/// Seconds between one look at a ship whose screen is open and the next.
const EVERY: f32 = 0.25;

pub struct ShipPlugin;

impl Plugin for ShipPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, open_ship_screens.in_set(UseStep::Screen))
            .add_systems(Last, send_ship_reports.before(SendSystems));
    }
}

/// The ship screen a client has open.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpenShip {
    /// The seat or pad it was opened on.
    pub(crate) pos: IVec3,
    last: Option<ShipReport>,
    /// Seconds until it's looked at again.
    due: f32,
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
        if !content.shows_ship(state) {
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
            due: 0.0,
        });
        connection.send(ServerMessage::OpenScreen {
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
        let Some(open) = &mut connection.bypass_change_detection().ship else {
            continue;
        };
        open.due -= time.delta_secs();
        if open.due > 0.0 {
            continue;
        }
        open.due = EVERY;
        let pos = open.pos;
        if !(ships.voxels.get(pos)).is_some_and(|state| content.shows_ship(state)) {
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
    held: Query<'w, 's, (Option<&'static Slots>, Option<&'static Tanks>)>,
    players: Query<'w, 's, (Entity, &'static Body, &'static Inventory), With<Player>>,
}

impl Ships<'_, '_> {
    /// The ship on the pad at `pos`, or under the seat there, if `pilot`
    /// and whoever is in its cabin flew it.
    pub fn report(&self, content: &Content, pos: IVec3, pilot: Entity) -> ShipReport {
        let layout = find(content, pos, |pos| self.voxels.get(pos));
        let mut problems = layout.problems;
        if layout.blocks.is_empty() {
            return ShipReport {
                problems,
                stats: None,
            };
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
                stats.life_support += part.life_support;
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

        let fluid_weight = |fluid: &str| {
            (content.default_state(fluid)).map_or(0.0, |state| content.state(state).weight)
        };
        let blocks = |amount: u64| amount as f32 / f32::from(FULL_FLUID);
        let mut fuel_weight = 0.0;
        for &pos in &layout.blocks {
            let Some((slots, tanks)) =
                (self.entities.get(pos)).and_then(|entity| self.held.get(entity).ok())
            else {
                continue;
            };
            let stacks = (slots.iter().flat_map(|slots| &slots.0))
                .flat_map(|group| group.slots.iter().flatten());
            stats.cargo += stacks.map(|stack| stack.weight(content)).sum::<f32>();
            for tank in tanks.iter().flat_map(|tanks| &tanks.0) {
                if let Some(fluid) = &tank.fluid {
                    let weight = blocks(tank.amount) * fluid_weight(fluid);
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
            false => fuels.first().map_or(0.0, |fuel| fluid_weight(fuel)),
        };

        for (entity, body, inventory) in &self.players {
            // A little up, so standing on a floor isn't being in it.
            let feet = (body.position + bevy::math::DVec3::Y * 0.01)
                .floor()
                .as_ivec3();
            if entity == pilot || layout.cabin.contains(&feet) {
                stats.travellers += 1;
                stats.carried += inventory.weight(content);
            }
        }

        let gravity = content.planet().map_or(1.0, |planet| planet.gravity);
        problems.extend(stats.problems(gravity));
        ShipReport {
            problems,
            stats: Some(stats),
        }
    }
}

#[cfg(test)]
mod tests;
