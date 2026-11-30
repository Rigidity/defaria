//! Fall damage: a player who lands after falling more than [`SAFE_FALL`]
//! blocks is hurt [`DAMAGE_PER_BLOCK`] for each block (or part of one)
//! past it, as Minecraft's players are (a twentieth of their health a
//! block), so a fall of about 23 blocks kills a player with full health.
//!
//! How far a player fell is from the highest it was since it last stood,
//! flew or was in a fluid, to where it landed: so a jump counts from its
//! top, and landing in water (or flying) breaks any fall. The server
//! follows each player's [`Fall`] after every physics step it takes
//! (`server::movement`), and a teleport starts it afresh.

use bevy::prelude::*;

use super::Damage;
use defaria_core::{fluid::FluidView, physics::Body, player::Player, stats::DamageCause};

/// The farthest a player falls unhurt, in blocks.
pub const SAFE_FALL: f64 = 3.0;
/// Health a fall takes for each block past [`SAFE_FALL`].
pub const DAMAGE_PER_BLOCK: f32 = 5.0;
/// How much of the body must be under a fluid for it to break a fall: a
/// puddle doesn't, a pool half a block deep does.
pub const FLUID_DEPTH: f64 = 0.25;

/// How far a player has fallen, since it last stood, flew or was in a
/// fluid, and the falls it landed from that haven't hurt it yet.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct Fall {
    /// The highest its feet were since; `None` to start from where they
    /// are next.
    peak: Option<f64>,
    /// Whether it's in the air, falling or jumping.
    airborne: bool,
    /// How far it fell, each time it landed since [`hurt_by_falls`] last
    /// took them.
    landed: Vec<f64>,
}

impl Fall {
    /// Starts afresh, from wherever the player is next: it was put
    /// somewhere.
    pub fn reset(&mut self) {
        self.peak = None;
        self.airborne = false;
    }

    /// Follows the player through a physics step that left it as `body`
    /// and `player` are, in the world `fluids` sees.
    pub fn after_step(&mut self, body: &Body, player: &Player, fluids: &FluidView) {
        let y = body.position.y;
        let aabb = body.aabb();
        let in_fluid = fluids
            .immersion(body.position.x, body.position.z, aabb.min.y, aabb.max.y)
            .is_some_and(|(_, depth)| depth >= FLUID_DEPTH);
        if player.flying || in_fluid {
            self.peak = Some(y);
            self.airborne = false;
            return;
        }
        let peak = self.peak.map_or(y, |peak| peak.max(y));
        if body.on_ground {
            if self.airborne && peak > y {
                self.landed.push(peak - y);
            }
            self.peak = Some(y);
            self.airborne = false;
        } else {
            self.peak = Some(peak);
            self.airborne = true;
        }
    }

    /// The falls landed since this was last asked.
    pub fn take_landed(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.landed)
    }
}

/// The health a fall of `distance` blocks takes.
pub fn fall_damage(distance: f64) -> f32 {
    // A fall of exactly a whole number of blocks, give or take rounding,
    // counts as that many.
    let past = (distance - SAFE_FALL - 1e-6).ceil().max(0.0);
    past as f32 * DAMAGE_PER_BLOCK
}

/// Hurts each player for the falls it landed from.
pub(super) fn hurt_by_falls(
    mut players: Query<(Entity, &mut Fall)>,
    mut damage: MessageWriter<Damage>,
) {
    for (entity, mut fall) in &mut players {
        if fall.landed.is_empty() {
            continue;
        }
        for distance in fall.take_landed() {
            let amount = fall_damage(distance);
            if amount > 0.0 {
                damage.write(Damage {
                    target: entity,
                    amount,
                    cause: DamageCause::Fall,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::{ecs::system::RunSystemOnce, math::DVec3};

    use super::*;
    use defaria_core::{
        content::{BlockState, block},
        physics::STEP,
        player::tests::{app as player_app, floor, spawn},
    };

    #[test]
    fn falls_past_three_blocks_hurt_a_block_at_a_time() {
        for (distance, damage) in [
            (0.0, 0.0),
            (1.25, 0.0),
            (3.0, 0.0),
            (3.0 + 1e-9, 0.0),
            (3.1, 5.0),
            (4.0, 5.0),
            (4.5, 10.0),
            (23.0, 100.0),
        ] {
            assert_eq!(fall_damage(distance), damage, "a fall of {distance}");
        }
    }

    /// The floor's top.
    const TOP: i32 = 10;

    /// A player's world: a floor at [`TOP`] with water `water` blocks deep
    /// on it.
    fn world(water: i32) -> App {
        player_app(IVec3::new(0, TOP, 0), STEP, move |pos: IVec3| {
            if pos.y < TOP {
                floor(TOP)(pos)
            } else if pos.y < TOP + water {
                block("water")
            } else {
                BlockState::AIR
            }
        })
    }

    /// Follows `player`'s fall through the step just taken.
    fn follow(app: &mut App, player: Entity) {
        app.world_mut()
            .run_system_once(
                move |fluids: FluidView, mut players: Query<(&Body, &Player, &mut Fall)>| {
                    let (body, state, mut fall) = players.get_mut(player).unwrap();
                    fall.after_step(body, state, &fluids);
                },
            )
            .unwrap();
    }

    /// A player dropped from `height` blocks above the floor of
    /// [`world`]`(water)`, stepped until it's landed: how far it fell,
    /// each time it landed.
    fn drop(height: f64, water: i32) -> Vec<f64> {
        let mut app = world(water);
        let feet = DVec3::new(0.5, TOP as f64 + height, 0.5);
        let player = spawn(&mut app, feet);
        app.world_mut().entity_mut(player).insert(Fall::default());
        let mut landed = Vec::new();
        for _ in 0..300 {
            app.update();
            follow(&mut app, player);
            landed.extend(
                app.world_mut()
                    .get_mut::<Fall>(player)
                    .unwrap()
                    .take_landed(),
            );
        }
        let body = app.world().get::<Body>(player).unwrap();
        assert!(body.on_ground || water > 0, "landed");
        landed
    }

    #[test]
    fn a_fall_is_measured_from_where_it_started_to_where_it_landed() {
        let landed = drop(10.0, 0);
        assert_eq!(landed.len(), 1, "{landed:?}");
        // From where it was after the first step, which spawning it took.
        assert!((landed[0] - 10.0).abs() < 0.01, "{landed:?}");
    }

    /// A pool deep enough breaks the fall, even onto its floor.
    #[test]
    fn water_breaks_a_fall() {
        assert_eq!(drop(30.0, 2), Vec::<f64>::new());
    }

    /// Going up and down by hand, as `after_step` sees it: a jump on flat
    /// ground lands from its top, flying down counts for nothing, and
    /// starting afresh forgets how high it was.
    #[test]
    fn jumps_count_from_their_top_and_flying_breaks_a_fall() {
        let mut app = world(0);
        let player = spawn(&mut app, DVec3::new(0.5, 200.0, 0.5));
        app.world_mut().entity_mut(player).insert(Fall::default());
        let step = |app: &mut App, y: f64, on_ground: bool, flying: bool| {
            let world = app.world_mut();
            let mut body = world.get_mut::<Body>(player).unwrap();
            body.position.y = y;
            body.on_ground = on_ground;
            world.get_mut::<Player>(player).unwrap().flying = flying;
            follow(app, player);
            app.world_mut()
                .get_mut::<Fall>(player)
                .unwrap()
                .take_landed()
        };
        let ground = 100.0;
        step(&mut app, ground, true, false);
        for y in [0.5, 1.0, 1.25, 0.8, 0.2] {
            assert!(step(&mut app, ground + y, false, false).is_empty());
        }
        assert_eq!(step(&mut app, ground, true, false), vec![1.25]);

        // Flying down from 20 up, then dropping the last 2.
        step(&mut app, ground + 20.0, false, true);
        step(&mut app, ground + 2.0, false, true);
        step(&mut app, ground + 1.0, false, false);
        assert_eq!(step(&mut app, ground, true, false), vec![2.0]);

        // Put somewhere lower mid-fall: it counts from there.
        step(&mut app, ground + 50.0, false, false);
        app.world_mut().get_mut::<Fall>(player).unwrap().reset();
        step(&mut app, ground + 4.0, false, false);
        assert_eq!(step(&mut app, ground, true, false), vec![4.0]);
    }
}
