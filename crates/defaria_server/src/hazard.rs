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
//!   their feet are, the sky light at their eyes, the time of day, the
//!   rain, and whether their eyes are in a fluid. A stat hurts them by its
//!   own `at_none` and `at_most` (`stats`).
//!
//! Contact damage starts on the first frame of contact, then at most
//! once per kind every [`HAZARD_TICK`]. At that same interval the stats'
//! changes add up in the player's [`HazardChanges`], which `stats`
//! takes with the stats' own changes as they tick (once a second). What protects from them (gear) is still to
//! come.

use bevy::{math::DVec3, prelude::*};

use crate::stats::{Damage, DamageCause, Dead, HazardChanges, StatSystems};
use defaria_core::{
    content::{
        Around, BlockBox, BlockState, Content,
        hazard::{Contact, Surroundings},
    },
    day::WorldTime,
    fluid::FluidView,
    game_mode::GameMode,
    light::{ChunkLight, sky_light},
    physics::{Aabb, Body, Shapes, WorldShapes},
    player::Player,
    weather::Weather,
    world::ChunkCoord,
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

/// The voxels `region` reaches into.
fn voxels_in(region: Aabb) -> impl Iterator<Item = IVec3> {
    let (min, max) = (region.min.floor().as_ivec3(), region.max.floor().as_ivec3());
    (min.x..=max.x).flat_map(move |x| {
        (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| IVec3::new(x, y, z)))
    })
}

/// Calls `found` with each block that `wants` takes in the voxels `region`
/// reaches into, where it is and its collision boxes, which may be none or
/// not reach `region`: the two halves of a voxel each on its own.
pub fn touching(
    shapes: &impl Shapes,
    fluids: &FluidView,
    region: Aabb,
    wants: impl Fn(BlockState) -> bool,
    mut found: impl FnMut(BlockState, IVec3, &[BlockBox]),
) {
    for pos in voxels_in(region) {
        let (coord, local) = ChunkCoord::split(pos);
        let Some(chunk) = (fluids.map.get(coord)).and_then(|e| fluids.chunks.get(e).ok()) else {
            continue;
        };
        match chunk.halves_at(local) {
            Some(halves) => {
                for half in halves.into_iter().filter(|&half| wants(half)) {
                    found(half, pos, &fluids.content.collision(half, &Around::AIR));
                }
            }
            None => {
                let state = chunk.at(local);
                if wants(state) {
                    found(state, pos, &shapes.shape(pos).unwrap_or_default());
                }
            }
        }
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
    let mut found: Vec<(usize, &Contact)> = Vec::new();
    let mut add = |block: usize| {
        if let Some(contact) = &content.blocks[block].contact
            && !found.iter().any(|(there, _)| *there == block)
        {
            found.push((block, contact));
        }
    };
    // Against its boxes, or in its voxel if it has none.
    let burns = |state| content.contact(state).is_some();
    touching(shapes, fluids, near, burns, |state, pos, boxes| {
        let touched = if boxes.is_empty() {
            Aabb::of_block(pos, &BlockBox::FULL).intersects(&body)
        } else {
            (boxes.iter()).any(|b| Aabb::of_block(pos, b).intersects(&near))
        };
        if touched {
            add(content.state(state).block);
        }
    });
    for pos in voxels_in(near) {
        let Some((kind, height)) = fluids.voxel(pos) else {
            continue;
        };
        if content.contact(kind).is_none() {
            continue;
        }
        let wet = |low: Vec3, high: Vec3| {
            let at = pos.as_dvec3();
            Aabb::new(at + low.as_dvec3(), at + high.as_dvec3()).intersects(&body)
        };
        // One that falls here is only where it's drawn.
        let touched = match fluids.fall(pos) {
            Some((_, fall)) => fall.bounds().any(|(low, high)| wet(low, high)),
            None => wet(Vec3::ZERO, Vec3::ONE.with_y(height)),
        };
        if touched {
            add(content.state(kind).block);
        }
    }
    found
}

/// When each kind may next hurt this player. Stepping back in during
/// the same interval doesn't charge a second hit.
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub(crate) struct ContactHits(Vec<(usize, f64)>);

/// Respawn and stat ticks must agree about the conditions at the eyes.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Air<'w, 's> {
    time: Option<Res<'w, WorldTime>>,
    weather: Option<Res<'w, Weather>>,
    lights: Query<'w, 's, &'static ChunkLight>,
}

impl Air<'_, '_> {
    pub(crate) fn at(&self, fluids: &FluidView, feet: DVec3, eye_height: f64) -> Surroundings {
        let eyes = feet + DVec3::Y * eye_height;
        let ticks = self.time.as_ref().map_or(0, |time| time.ticks);
        Surroundings {
            feet: feet.y,
            sky_light: sky_light(&fluids.map, &self.lights, eyes.floor().as_ivec3()),
            time: fluids
                .content
                .planet()
                .map_or(0., |p| p.sky.time_of_day(ticks as f64)),
            rain: self.weather.as_ref().map_or(0., |weather| weather.rain),
            submerged: fluids.fluid_at(eyes).is_some(),
        }
    }
}

/// What survival players touch and their planet's
/// atmosphere hurt them and change their stats.
fn apply_hazards(
    time: Res<Time>,
    content: Res<Content>,
    air: Air,
    shapes: WorldShapes,
    fluids: FluidView,
    mut since: Local<f32>,
    mut players: Query<
        (
            Entity,
            &Body,
            &Player,
            Option<&mut HazardChanges>,
            Option<&mut ContactHits>,
            Option<&GameMode>,
            Option<&defaria_core::worn::Worn>,
        ),
        (Without<Dead>, Without<crate::respawn_point::CheckAir>),
    >,
    mut damage: MessageWriter<Damage>,
    mut commands: Commands,
) {
    *since += time.delta_secs();
    let mut ticks = 0;
    while *since >= HAZARD_TICK {
        *since -= HAZARD_TICK;
        ticks += 1;
    }
    if time.delta_secs() == 0.0 {
        return;
    }
    let seconds = HAZARD_TICK * ticks as f32;
    let planet = content.planet();
    let atmosphere = planet.map_or(&[][..], |planet| &planet.atmosphere[..]);
    for (entity, body, player, there, hits, mode, worn) in &mut players {
        if mode.is_none_or(|mode| mode.is_creative()) {
            if let Some(mut there) = there {
                there.set_if_neq(HazardChanges::default());
            }
            continue;
        }
        let mut rates = HazardChanges::default();
        let mut contact_scale = 1.0_f32;
        let mut breath_scale = 1.0_f32;
        for gear in worn
            .into_iter()
            .flat_map(|w| w.0.values())
            .filter_map(|s| content.wear(s.item))
        {
            contact_scale = contact_scale.min(1.0 - gear.contact_protection);
            breath_scale = breath_scale.min(1.0 - gear.breath_protection);
        }

        let now = time.elapsed_secs_f64();
        let mut new_hits = ContactHits::default();
        let hits = match hits {
            Some(hits) => hits.into_inner(),
            None => &mut new_hits,
        };
        hits.0.retain(|(_, until)| *until > now);
        for (kind, contact) in contacts(&content, &shapes, &fluids, body.aabb()) {
            if let Some(id) = &contact.empties {
                rates.empties.push(id.clone());
            }
            if contact_scale > 0.0
                && contact.damage > 0.0
                && !hits.0.iter().any(|(k, _)| *k == kind)
            {
                hits.0.push((kind, now + f64::from(HAZARD_TICK)));
                damage.write(Damage {
                    target: entity,
                    amount: contact.damage * contact_scale * HAZARD_TICK,
                    cause: DamageCause::Contact(contact.death.clone()),
                });
            }
            if ticks == 0 {
                continue;
            }
            for (id, rate) in &contact.stats {
                rates.add(id, *rate * seconds);
            }
        }
        if !new_hits.0.is_empty() {
            commands.entity(entity).insert(new_hits);
        }
        if ticks > 0 && !atmosphere.is_empty() {
            let around = air.at(&fluids, body.position, player.eye_height);
            for effect in atmosphere {
                if effect.when.holds(&around) {
                    let scale = if effect.rate < 0.0
                        && content.stat(&effect.stat).is_some_and(|s| s.breath)
                    {
                        breath_scale
                    } else {
                        1.0
                    };
                    rates.add(&effect.stat, effect.rate * scale * seconds);
                }
            }
        }
        // `stats` changes the stats by them, with their own rates, so one
        // a hazard drains reaches none (and hurts) whatever its own rate.
        if rates.amounts.is_empty() && rates.empties.is_empty() {
            continue;
        }
        match there {
            Some(mut there) => {
                there.empties = rates.empties;
                for (id, amount) in rates.amounts {
                    there.add(&id, amount);
                }
            }
            None => {
                commands.entity(entity).insert(rates);
            }
        }
    }
}

#[cfg(test)]
mod tests;
