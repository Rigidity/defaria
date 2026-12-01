//! Hazards: what the world does to survival players, as the content says
//! (`defaria_core::content::hazard`).
//!
//! - **Contact:** a block or fluid with `contact` (lava) takes its
//!   `damage` from a survival player in it or touching it, a [`Damage`]
//!   like any other, and changes their stats by its `stats`. A player is
//!   in a fluid when their body reaches below its surface in a voxel, and
//!   touches a block when their body is within [`TOUCH`] of its collision
//!   boxes (standing on it, or against it); one with no collision boxes
//!   (a plant) when their body is in its voxel. Each kind counts once,
//!   however many voxels of it they touch.
//! - **Atmosphere:** each of the world's planet's `atmosphere` effects
//!   changes a stat of each survival player where it holds: by how high
//!   their feet are, the sky light at their eyes, the time of day. A stat
//!   hurts them by its own `at_none` (`stats`).
//!
//! Both act every [`HAZARD_TICK`], amounts being a second's, on survival
//! players who are alive. What protects from them (gear) is still to
//! come.

use bevy::{math::DVec3, prelude::*};

use crate::stats::{Damage, DamageCause, Dead, StatSystems};
use defaria_core::{
    content::{BlockBox, Content, hazard::Contact},
    day::WorldTime,
    fluid::FluidView,
    game_mode::GameMode,
    light::ChunkLight,
    physics::{Aabb, Body, Shapes, WorldShapes},
    player::Player,
    stats::Stats,
    world::{ChunkCoord, ChunkMap},
};

/// Seconds between each hazard's change: amounts are a second's, a
/// share at a time.
pub const HAZARD_TICK: f32 = 0.5;
/// How near a block's collision boxes a body counts as touching it, in
/// blocks.
pub const TOUCH: f64 = 0.01;

pub struct HazardPlugin;

impl Plugin for HazardPlugin {
    fn build(&self, app: &mut App) {
        // Before damage is taken, so a tick's hurts this frame.
        app.add_systems(Update, apply_hazards.before(StatSystems));
    }
}

/// The kinds of contact a body with `body` as its box is in or touching:
/// each block's once.
pub fn contacts<'c>(
    content: &'c Content,
    shapes: &impl Shapes,
    fluids: &FluidView,
    body: Aabb,
) -> Vec<(usize, &'c Contact)> {
    let near = Aabb::new(
        body.min - DVec3::splat(TOUCH),
        body.max + DVec3::splat(TOUCH),
    );
    let (min, max) = (near.min.floor().as_ivec3(), near.max.floor().as_ivec3());
    let mut found: Vec<(usize, &Contact)> = Vec::new();
    let mut add = |block: usize| {
        if let Some(contact) = &content.blocks[block].contact
            && !found.iter().any(|(there, _)| *there == block)
        {
            found.push((block, contact));
        }
    };
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let pos = IVec3::new(x, y, z);
                let Some((state, fluid)) = fluids.get_with_fluid(pos) else {
                    continue;
                };
                let block = content.state(state).block;
                if content.blocks[block].contact.is_some() {
                    let boxes = shapes.shape(pos).unwrap_or_default();
                    let touched = if boxes.is_empty() {
                        Aabb::of_block(pos, &BlockBox::FULL).intersects(&body)
                    } else {
                        (boxes.iter()).any(|b| Aabb::of_block(pos, b).intersects(&near))
                    };
                    if touched {
                        add(block);
                    }
                }
                if let Some(fluid) = fluid
                    && content.contact(fluid.kind).is_some()
                    && let Some((_, height)) = fluids.voxel(pos)
                {
                    let wet = Aabb::new(
                        pos.as_dvec3(),
                        pos.as_dvec3() + DVec3::new(1.0, f64::from(height), 1.0),
                    );
                    if wet.intersects(&body) {
                        add(content.state(fluid.kind).block);
                    }
                }
            }
        }
    }
    found
}

/// The sky light at `pos`, if its chunk is loaded and lit.
fn sky_light(map: &ChunkMap, lights: &Query<&ChunkLight>, pos: IVec3) -> Option<u8> {
    let (coord, local) = ChunkCoord::split(pos);
    let light = lights.get(map.get(coord)?).ok()?;
    Some(light.at(local).get(defaria_core::light::SKY))
}

/// Every [`HAZARD_TICK`], what survival players touch and their planet's
/// atmosphere hurt them and change their stats.
fn apply_hazards(
    time: Res<Time>,
    content: Res<Content>,
    world_time: Option<Res<WorldTime>>,
    shapes: WorldShapes,
    fluids: FluidView,
    lights: Query<&ChunkLight>,
    mut since: Local<f32>,
    mut players: Query<(Entity, &Body, &Player, &mut Stats, Option<&GameMode>), Without<Dead>>,
    mut damage: MessageWriter<Damage>,
) {
    *since += time.delta_secs();
    let mut ticks = 0;
    while *since >= HAZARD_TICK {
        *since -= HAZARD_TICK;
        ticks += 1;
    }
    if ticks == 0 {
        return;
    }
    let seconds = HAZARD_TICK * ticks as f32;
    let planet = content.planet();
    let atmosphere = planet.map_or(&[][..], |planet| &planet.atmosphere[..]);
    let time_of_day = planet.map_or(0.0, |planet| {
        let ticks = world_time.as_ref().map_or(0, |time| time.ticks);
        planet.sky.time_of_day(ticks as f64)
    });
    for (entity, body, player, mut stats, mode) in &mut players {
        if mode.is_none_or(|mode| mode.is_creative()) {
            continue;
        }
        let mut changes: Vec<(&str, f32)> = Vec::new();
        for (_, contact) in contacts(&content, &shapes, &fluids, body.aabb()) {
            if contact.damage > 0.0 {
                damage.write(Damage {
                    target: entity,
                    amount: contact.damage * seconds,
                    cause: DamageCause::Contact(contact.death.clone()),
                });
            }
            changes.extend(contact.stats.iter().map(|(id, rate)| (id.as_str(), *rate)));
        }
        if !atmosphere.is_empty() {
            let at = (body.position + DVec3::Y * player.eye_height)
                .floor()
                .as_ivec3();
            let light = sky_light(&fluids.map, &lights, at);
            for effect in atmosphere {
                if effect.when.holds(body.position.y, light, time_of_day) {
                    changes.push((&effect.stat, effect.rate));
                }
            }
        }
        if changes.is_empty() {
            continue;
        }
        // Marked changed (and sent) only if one did.
        let mut changed = false;
        for (id, rate) in changes {
            if let Some(stat) = stats.bypass_change_detection().get_mut(id) {
                changed |= stat.change(rate * seconds) != 0.0;
            }
        }
        if changed {
            stats.set_changed();
        }
    }
}

#[cfg(test)]
mod tests;
