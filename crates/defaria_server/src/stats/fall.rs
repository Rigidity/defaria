//! Fall damage: a player who lands after falling further than is safe is
//! hurt for each block (or part of one) past it, as the planet's player
//! says (its `fall`, [`FallRules`]), less or more by the block it lands on
//! (its `fall_damage`). Its height counts as much as the planet's gravity:
//! at half, a fall of 20 blocks hurts as one of 10.
//!
//! How far a player fell is from the highest it was since it last stood,
//! could fly (in creative) or was in a fluid, to where it landed: so a
//! jump counts from its top, and landing in water breaks any fall. The
//! server follows each player's [`Fall`] after every physics step it takes
//! (`server::movement`), and a teleport starts it afresh.

use bevy::{math::DVec3, prelude::*};

use super::{Damage, DamageCause};
use crate::hazard::{TOUCH, touching};
use defaria_core::{
    content::{Content, FallRules},
    fluid::FluidView,
    physics::{Aabb, Body, Shapes},
    player::Player,
};

/// How far a player has fallen, since it last stood, flew or was in a
/// fluid, and the falls it landed from that haven't hurt it yet.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct Fall {
    /// The highest its feet were since; `None` to start from where they
    /// are next.
    peak: Option<f64>,
    /// Whether it's in the air, falling or jumping.
    airborne: bool,
    /// The falls it landed from since [`hurt_by_falls`] last took them.
    landed: Vec<Landing>,
}

/// A fall landed from.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Landing {
    /// How far it fell, in blocks.
    pub distance: f64,
    /// How much of its damage it does, by what it landed on ([`softest`]).
    pub share: f32,
}

impl Fall {
    /// Starts afresh, from wherever the player is next, forgetting
    /// falls it landed and hasn't been hurt by yet: it was put somewhere.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Follows the player through a physics step that left it as `body`
    /// and `player` are, in the world `fluids` sees, by `rules`. Where
    /// falls don't hurt, it only forgets.
    pub fn after_step(
        &mut self,
        body: &Body,
        player: &Player,
        shapes: &impl Shapes,
        fluids: &FluidView,
        rules: Option<&FallRules>,
    ) {
        let Some(rules) = rules else {
            self.reset();
            return;
        };
        let y = body.position.y;
        let aabb = body.aabb();
        let in_fluid = fluids
            .immersion(body.position.x, body.position.z, aabb.min.y, aabb.max.y)
            .is_some_and(|(_, depth)| depth >= rules.fluid);
        // A creative player isn't hurt by falls, and one that switches to
        // survival mid-air falls from there.
        let braking = player.lift_airborne
            && player.lift.is_some_and(|lift| {
                lift.payment(player.lift_credit).is_none() && player.lift_cost == 0
            })
            || !body.on_ground && player.lift_cost > 0 && body.velocity.y >= 0.;
        if player.flying || player.can_fly || in_fluid || braking {
            self.peak = Some(y);
            self.airborne = false;
            return;
        }
        let peak = self.peak.map_or(y, |peak| peak.max(y));
        if body.on_ground {
            if self.airborne && peak > y {
                // A step moves down, then sideways, so it can land on a
                // block's edge and end past it.
                let across = (body.previous - body.position).with_y(0.0);
                self.landed.push(Landing {
                    distance: peak - y,
                    share: softest(shapes, fluids, aabb.stretch(across)),
                });
            }
            self.peak = Some(y);
            self.airborne = false;
        } else {
            self.peak = Some(peak);
            self.airborne = true;
        }
    }

    /// The falls landed since this was last asked.
    pub fn take_landed(&mut self) -> Vec<Landing> {
        std::mem::take(&mut self.landed)
    }

    /// Lands a fall of `distance` on something that does all its damage,
    /// for tests of what takes it.
    #[cfg(test)]
    pub(crate) fn land(&mut self, distance: f64) {
        self.landed.push(Landing {
            distance,
            share: 1.0,
        });
    }
}

/// How much of a fall's damage landing on what's under `body` does: the
/// least `fall_damage` of the blocks it stands on, all of it on none.
fn softest(shapes: &impl Shapes, fluids: &FluidView, body: Aabb) -> f32 {
    let under = Aabb::new(body.min - DVec3::Y * TOUCH, body.max);
    let mut least: Option<f32> = None;
    touching(
        shapes,
        fluids,
        under,
        |_| true,
        |state, pos, boxes| {
            if (boxes.iter()).any(|b| Aabb::of_block(pos, b).intersects(&under)) {
                let share = fluids.content.block_of(state).fall_damage;
                least = Some(least.map_or(share, |least| least.min(share)));
            }
        },
    );
    least.unwrap_or(1.0)
}

/// The health a fall of `distance` blocks takes.
pub fn fall_damage(rules: &FallRules, distance: f64) -> f32 {
    // A fall of a whole number of blocks, give or take rounding (feet
    // put somewhere in `f32`), counts as that many.
    let past = (distance - rules.safe - 1e-3).ceil().max(0.0);
    past as f32 * rules.damage
}

/// Hurts each player for the falls it landed from.
pub(super) fn hurt_by_falls(
    content: Res<Content>,
    mut players: Query<(Entity, &mut Fall)>,
    mut damage: MessageWriter<Damage>,
) {
    let Some(rules) = &content.player_rules().fall else {
        return;
    };
    // Landing from as high where the pull is half is as hard as from half
    // as high.
    let gravity = content.gravity();
    for (entity, mut fall) in &mut players {
        if fall.landed.is_empty() {
            continue;
        }
        for Landing { distance, share } in fall.take_landed() {
            let amount = fall_damage(rules, distance * gravity) * share;
            if amount > 0.0 {
                damage.write(Damage {
                    target: entity,
                    amount,
                    cause: DamageCause::Fall(rules.death.clone()),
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
        content::{BlockState, FULL_FLUID, block, fixture},
        physics::{STEP, WorldShapes},
        player::tests::{app as player_app, floor, spawn},
        world::{Chunk, ChunkCoord, ChunkMap, VoxelFluid},
    };

    /// The fixture's player's: 5 blocks are safe, and each past them takes 3.
    fn rules() -> FallRules {
        fixture().player_rules().fall.clone().unwrap()
    }

    #[test]
    fn falls_past_five_blocks_hurt_a_block_at_a_time() {
        for (distance, damage) in [
            (0.0, 0.0),
            (1.25, 0.0),
            (5.0, 0.0),
            (5.0 + 3e-6, 0.0),
            (5.1, 3.0),
            (6.0, 3.0),
            (6.5, 6.0),
            (10.0, 15.0),
            (38.0, 99.0),
            (38.5, 102.0),
        ] {
            assert_eq!(
                fall_damage(&rules(), distance),
                damage,
                "a fall of {distance}"
            );
        }
    }

    /// The floor's top.
    const TOP: i32 = 10;

    /// A player's world: a floor whose top is [`TOP`], with `water`
    /// thousandths of a block of water on it, around the player's column.
    fn world(water: u16) -> App {
        let mut app = player_app(IVec3::new(0, TOP, 0), STEP, floor(TOP));
        if water > 0 {
            let (coord, local) = ChunkCoord::split(IVec3::new(0, TOP, 0));
            let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
            let mut chunk = app.world_mut().get_mut::<Chunk>(entity).unwrap();
            let fluid = VoxelFluid::of(block("water"), water);
            assert!(chunk.set_fluid_at(local, fluid, FULL_FLUID));
        }
        app
    }

    /// A survival player (it can't fly) with its feet at `feet`, its fall
    /// followed.
    fn survivor(app: &mut App, feet: DVec3) -> Entity {
        let player = spawn(app, feet);
        let mut entity = app.world_mut().entity_mut(player);
        entity.insert(Fall::default());
        entity.get_mut::<Player>().unwrap().can_fly = false;
        player
    }

    /// Follows `player`'s fall through the step just taken, by the
    /// fixture's player's rules but breaking in `fluid` of its body.
    fn follow(app: &mut App, player: Entity, fluid: f64) {
        let rules = FallRules { fluid, ..rules() };
        app.world_mut()
            .run_system_once(
                move |shapes: WorldShapes,
                      fluids: FluidView,
                      mut players: Query<(&Body, &Player, &mut Fall)>| {
                    let (body, state, mut fall) = players.get_mut(player).unwrap();
                    fall.after_step(body, state, &shapes, &fluids, Some(&rules));
                },
            )
            .unwrap();
    }

    /// How far each fall it landed since this last asked was.
    fn take_landed(app: &mut App, player: Entity) -> Vec<f64> {
        let mut fall = app.world_mut().get_mut::<Fall>(player).unwrap();
        (fall.take_landed().iter())
            .map(|landing| landing.distance)
            .collect()
    }

    /// A player dropped from `height` blocks above the floor of
    /// [`world`]`(water)`, stepped until it's landed: how far it fell,
    /// each time it landed, where `fluid` of its body breaks a fall.
    fn drop(height: f64, water: u16, fluid: f64) -> Vec<f64> {
        let mut app = world(water);
        let player = survivor(&mut app, DVec3::new(0.5, TOP as f64 + height, 0.5));
        let mut landed = Vec::new();
        for _ in 0..300 {
            app.update();
            follow(&mut app, player, fluid);
            landed.extend(take_landed(&mut app, player));
        }
        let body = app.world().get::<Body>(player).unwrap();
        assert!(body.on_ground || water >= 500, "landed, or swimming");
        landed
    }

    #[test]
    fn a_fall_is_measured_from_where_it_started_to_where_it_landed() {
        let landed = drop(10.0, 0, 0.25);
        assert_eq!(landed.len(), 1, "{landed:?}");
        // From where it was after the first step, which spawning it took.
        assert!((landed[0] - 10.0).abs() < 0.01, "{landed:?}");
    }

    /// A block of water breaks a fall onto the floor under it; a film too
    /// shallow to swim in doesn't, unless the player's falls say so much
    /// is enough.
    #[test]
    fn water_breaks_a_fall_but_a_film_doesnt() {
        assert_eq!(drop(30.0, 1000, 0.25), Vec::<f64>::new());
        let landed = drop(10.0, 100, 0.25);
        assert_eq!(landed.len(), 1, "{landed:?}");
        assert!((landed[0] - 10.0).abs() < 0.01, "{landed:?}");
        assert_eq!(drop(10.0, 100, 0.03), Vec::<f64>::new());
    }

    /// How much of a fall's damage landing does is the block's landed on,
    /// the softest of several; what's a block further down has no say.
    #[test]
    fn soft_blocks_break_falls() {
        let look = r#"model: "fixture:cube", textures: { all: "fixture:crate_side" }"#;
        let content = defaria_core::testing::test_content(&[
            (
                "blocks/hay.json5",
                &format!("{{ {look}, fall_damage: 0.25 }}"),
            ),
            (
                "blocks/spikes.json5",
                &format!("{{ {look}, fall_damage: 2 }}"),
            ),
        ]);
        let state = |id: &str| content.default_state(id).unwrap();
        let (hay, spikes, stone) = (state("test:hay"), state("test:spikes"), block("stone"));
        // Standing at 0.5 on the floor, or at 1.0, over two blocks of it.
        for (x, under, share) in [
            (0.5, [stone, hay], 1.0),
            (0.5, [hay, stone], 0.25),
            (0.5, [spikes, hay], 2.0),
            (1.0, [stone, hay], 0.25),
            (1.0, [spikes, stone], 1.0),
        ] {
            let mut app = world(0);
            app.insert_resource(content.clone());
            let (coord, local) = ChunkCoord::split(IVec3::new(0, TOP - 1, 0));
            let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
            let mut chunk = app.world_mut().get_mut::<Chunk>(entity).unwrap();
            for (i, state) in (0..).zip(under) {
                chunk.set_at(local + IVec3::X * i, state);
                // Under those: never landed on.
                chunk.set_at(local + IVec3::new(i, -1, 0), hay);
            }
            let feet = DVec3::new(x, f64::from(TOP), 0.5);
            let found = app
                .world_mut()
                .run_system_once(move |shapes: WorldShapes, fluids: FluidView| {
                    let body = Body::new(feet, defaria_core::player::SIZE, 0.0);
                    softest(&shapes, &fluids, body.aabb())
                })
                .unwrap();
            assert_eq!(found, share, "at {x} on {under:?}");
        }
    }

    /// A fall lands with the share of what it lands on.
    #[test]
    fn a_landing_goes_by_the_block_under_it() {
        let look = r#"model: "fixture:cube", textures: { all: "fixture:crate_side" }"#;
        let hay = format!("{{ {look}, fall_damage: 0.25 }}");
        let content = defaria_core::testing::test_content(&[("blocks/hay.json5", &hay)]);
        let hay = content.default_state("test:hay").unwrap();
        for (under, share) in [(block("stone"), 1.0), (hay, 0.25)] {
            let mut app = world(0);
            app.insert_resource(content.clone());
            let (coord, local) = ChunkCoord::split(IVec3::new(0, TOP - 1, 0));
            let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
            let mut chunk = app.world_mut().get_mut::<Chunk>(entity).unwrap();
            chunk.set_at(local, under);
            let player = survivor(&mut app, DVec3::new(0.5, TOP as f64 + 8.0, 0.5));
            for _ in 0..120 {
                app.update();
                follow(&mut app, player, 0.25);
            }
            let landed = app
                .world_mut()
                .get_mut::<Fall>(player)
                .unwrap()
                .take_landed();
            let [landing] = landed[..] else {
                panic!("one landing: {landed:?}")
            };
            assert_eq!(landing.share, share);
            assert!((landing.distance - 8.0).abs() < 0.01, "{landing:?}");
        }
    }

    /// A step that lands on a block and carries on over its edge, ending
    /// on nothing or on another block, still lands on that block.
    #[test]
    fn landing_on_an_edge_counts_the_block_left_behind() {
        let look = r#"model: "fixture:cube", textures: { all: "fixture:crate_side" }"#;
        let hay = format!("{{ {look}, fall_damage: 0.25 }}");
        let content = defaria_core::testing::test_content(&[("blocks/hay.json5", &hay)]);
        let hay = content.default_state("test:hay").unwrap();
        // One block of hay on the floor, whose far side is at 1.
        let past = 1.0 + defaria_core::player::SIZE.x / 2.0 + 0.02;
        let (stone, air) = (block("stone"), BlockState::AIR);
        for (from, beside, share) in [
            (past - 0.1, air, 0.25),
            (past - 0.1, stone, 0.25),
            (past, air, 1.0),
            (past, stone, 1.0),
        ] {
            let mut app = world(0);
            app.insert_resource(content.clone());
            let (coord, local) = ChunkCoord::split(IVec3::new(0, TOP, 0));
            let entity = app.world().resource::<ChunkMap>().get(coord).unwrap();
            let mut chunk = app.world_mut().get_mut::<Chunk>(entity).unwrap();
            chunk.set_at(local, hay);
            chunk.set_at(local + IVec3::X, beside);
            let top = f64::from(TOP) + 1.0;
            let player = survivor(&mut app, DVec3::new(from, top + 8.0, 0.5));
            follow(&mut app, player, 0.25);
            let mut body = app.world_mut().get_mut::<Body>(player).unwrap();
            body.previous = DVec3::new(from, top + 0.5, 0.5);
            body.position = DVec3::new(past, top, 0.5);
            body.on_ground = true;
            follow(&mut app, player, 0.25);
            let mut fall = app.world_mut().get_mut::<Fall>(player).unwrap();
            let landed = fall.take_landed();
            let shares: Vec<f32> = landed.iter().map(|landing| landing.share).collect();
            assert_eq!(shares, [share], "from {from}, beside {beside:?}");
        }
    }

    /// How falls hurt, and what's said of one that kills, is the planet's
    /// player's; with no `fall`, they don't, and aren't followed.
    #[test]
    fn falls_hurt_as_the_player_says() {
        #[derive(Resource, Default)]
        struct Hurts(Vec<(f32, DamageCause)>);
        let hurts_at = |gravity: f32, fall: &str, share: f32| {
            let mut content = defaria_core::testing::test_content(&[(
                "patches/fixture/players/human.json5",
                &format!("{{ fall: {fall} }}"),
            )]);
            for planet in &mut content.planets {
                planet.gravity = gravity;
            }
            let mut app = App::new();
            app.insert_resource(content)
                .init_resource::<Hurts>()
                .add_message::<Damage>()
                .add_systems(
                    Update,
                    (
                        hurt_by_falls,
                        |mut damage: MessageReader<Damage>, mut hurts: ResMut<Hurts>| {
                            hurts.0 = (damage.read())
                                .map(|damage| (damage.amount, damage.cause.clone()))
                                .collect();
                        },
                    )
                        .chain(),
                );
            let mut fall = Fall::default();
            fall.landed.push(Landing {
                distance: 4.0,
                share,
            });
            app.world_mut().spawn(fall);
            app.update();
            app.world_mut().remove_resource::<Hurts>().unwrap().0
        };
        let hurts = |fall: &str, share| hurts_at(1.0, fall, share);
        let death = "{player} shattered";
        assert_eq!(
            hurts(
                &format!(r#"{{ safe: 2, damage: 10, death: "{death}" }}"#),
                1.0
            ),
            [(20.0, DamageCause::Fall(death.into()))]
        );
        let hurt = |share| hurts("{ safe: 2, damage: 10 }", share);
        assert_eq!(hurt(0.25)[0].0, 5.0, "on something soft");
        assert_eq!(hurt(0.0), [], "on something that breaks any fall");
        assert_eq!(
            DamageCause::Fall(death.into()).death_message("Ada"),
            "Ada shattered"
        );
        assert_eq!(hurts("null", 1.0), []);
        // The 4 blocks count as 8 at twice the gravity, and 2 at half.
        let pulled = |gravity| hurts_at(gravity, "{ safe: 2, damage: 10 }", 1.0);
        assert_eq!(pulled(2.0)[0].0, 60.0);
        assert_eq!(pulled(0.5), []);

        let mut app = world(0);
        let player = survivor(&mut app, DVec3::new(0.5, 200.0, 0.5));
        app.update();
        app.world_mut()
            .run_system_once(
                move |shapes: WorldShapes,
                      fluids: FluidView,
                      mut players: Query<(&Body, &Player, &mut Fall)>| {
                    let (body, state, mut fall) = players.get_mut(player).unwrap();
                    fall.after_step(body, state, &shapes, &fluids, None);
                    assert_eq!(*fall, Fall::default());
                },
            )
            .unwrap();
    }

    /// Going up and down by hand, as `after_step` sees it: a jump on flat
    /// ground lands from its top, flying down counts for nothing, and
    /// starting afresh forgets how high it was.
    #[test]
    fn jumps_count_from_their_top_and_flying_breaks_a_fall() {
        let mut app = world(0);
        let player = survivor(&mut app, DVec3::new(0.5, 200.0, 0.5));
        let step = |app: &mut App, y: f64, on_ground: bool, flying: bool| {
            let world = app.world_mut();
            let mut body = world.get_mut::<Body>(player).unwrap();
            body.position.y = y;
            body.on_ground = on_ground;
            world.get_mut::<Player>(player).unwrap().flying = flying;
            follow(app, player, 0.25);
            take_landed(app, player)
        };
        let ground = 100.0;
        step(&mut app, ground, true, false);
        for y in [0.5, 1.0, 1.25, 0.8, 0.2] {
            assert!(step(&mut app, ground + y, false, false).is_empty());
        }
        assert_eq!(step(&mut app, ground, true, false), vec![1.25]);

        // Ground collision zeroes vertical speed. Spending energy on
        // the impact tick does not mean the pilot arrested the fall.
        step(&mut app, ground + 40.0, false, false);
        app.world_mut().get_mut::<Player>(player).unwrap().lift_cost = 1;
        assert_eq!(step(&mut app, ground, true, false), vec![40.0]);
        app.world_mut().get_mut::<Player>(player).unwrap().lift_cost = 0;

        // Flying down from 20 up, then dropping the last 2.
        step(&mut app, ground + 20.0, false, true);
        step(&mut app, ground + 2.0, false, true);
        step(&mut app, ground + 1.0, false, false);
        assert_eq!(step(&mut app, ground, true, false), vec![2.0]);

        // Able to fly (creative) mid-fall: it counts from where it stopped
        // being able to.
        step(&mut app, ground + 30.0, false, false);
        app.world_mut().get_mut::<Player>(player).unwrap().can_fly = true;
        step(&mut app, ground + 10.0, false, false);
        app.world_mut().get_mut::<Player>(player).unwrap().can_fly = false;
        step(&mut app, ground + 6.0, false, false);
        assert_eq!(step(&mut app, ground, true, false), vec![10.0]);

        // Starting afresh forgets a fall landed and not yet taken.
        let mut fall = app.world_mut().get_mut::<Fall>(player).unwrap();
        fall.land(20.0);
        fall.reset();
        assert!(fall.take_landed().is_empty());

        // Put somewhere lower mid-fall: it counts from there.
        step(&mut app, ground + 50.0, false, false);
        app.world_mut().get_mut::<Fall>(player).unwrap().reset();
        step(&mut app, ground + 4.0, false, false);
        assert_eq!(step(&mut app, ground, true, false), vec![4.0]);
    }
}
