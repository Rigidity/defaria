use std::time::Duration;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use defaria_core::{
    content::{
        BlockState, FULL_FLUID, block, fixture,
        hazard::{Atmosphere, AtmosphereWhen},
        slab,
    },
    day::WorldTime,
    net::{ClientLink, link},
    player::{Look, player},
    stats::Stats,
    testing::MAX_HEALTH,
    weather::Weather,
    world::VoxelBlock,
    world::VoxelFluid,
    world::Voxels,
};

use super::*;
use crate::{
    server::{Connection, PlayerInputs},
    stats::{STAT_TICK, StatsPlugin},
    testing::world_app,
};

/// Where the tests' player stands: on a stone floor in a box of air.
const FEET: IVec3 = IVec3::new(8, 31, 8);

fn app(content: Content) -> App {
    let mut app = world_app(content)
        .plugins((StatsPlugin, HazardPlugin))
        .resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .build();
    let mut voxels = vec![];
    for y in FEET.y - 1..FEET.y + 4 {
        for x in 5..12 {
            for z in 5..12 {
                let state = if y == FEET.y - 1 {
                    block("stone")
                } else {
                    BlockState::AIR
                };
                voxels.push((IVec3::new(x, y, z), state));
            }
        }
    }
    set(&mut app, &voxels);
    app
}

fn set(app: &mut App, voxels: &[(IVec3, BlockState)]) {
    let voxels = voxels.to_vec();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    app.update();
}

/// A survival player standing on the floor.
fn spawn_player(app: &mut App, mode: GameMode) -> (Entity, ClientLink) {
    spawn_at(app, mode, FEET.as_dvec3() + DVec3::new(0.5, 0.0, 0.5))
}

fn spawn_at(app: &mut App, mode: GameMode, feet: DVec3) -> (Entity, ClientLink) {
    let (client, server) = link();
    let player = app
        .world_mut()
        .spawn((
            Name::new("Ada"),
            player(feet, Look::default()),
            mode,
            Connection::new(server),
            PlayerInputs::new(true),
        ))
        .id();
    app.update();
    (player, client)
}

fn seconds(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / 0.05).round() as usize {
        app.update();
    }
}

fn stat(app: &App, player: Entity, id: &str) -> f32 {
    app.world()
        .get::<Stats>(player)
        .unwrap()
        .get(id)
        .unwrap()
        .value
}

/// Compare two survival players over the same four seconds of exposure.
#[test]
fn worn_protection_reduces_contact_damage_and_breath_loss() {
    use defaria_core::{inventory::ItemStack, worn::Worn};
    let mut content = defaria_core::testing::test_content(&[(
        "stats/air.json5",
        r##"{name:"Air",max:100,color:"#83d9e6",breath:true}"##,
    )]);
    content
        .planets
        .iter_mut()
        .find(|p| p.id == "fixture:home")
        .unwrap()
        .atmosphere = vec![Atmosphere {
        stat: "test:air".into(),
        rate: -4.,
        when: default(),
    }];
    let pack = content.default_item("fixture:flight_pack").unwrap();
    let mut app = app(content);
    // Spawning advances a frame. Neither player should breathe the atmosphere
    // before both are present and the pack is equipped.
    app.world_mut().resource_mut::<Time<Virtual>>().pause();
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    let (bare, _) = spawn_player(&mut app, GameMode::Survival);
    let mut worn = Worn::default();
    worn.0.insert("back".into(), ItemStack::new(pack, 1));
    app.world_mut().entity_mut(player).insert(worn);
    set(&mut app, &[(FEET, block("lava"))]);
    app.world_mut().resource_mut::<Time<Virtual>>().unpause();
    seconds(&mut app, 4.);
    let loss = |id, stat_id| 100. - stat(&app, id, stat_id);
    assert!(loss(bare, "health") > 0.);
    assert_eq!(loss(player, "health") * 4., loss(bare, "health"));
    assert!(loss(bare, "test:air") > 0.);
    assert_eq!(loss(player, "test:air") * 2., loss(bare, "test:air"));
}

#[test]
fn lava_burns_a_survival_player_in_it() {
    let mut app = app(fixture().clone());
    let (player, mut client) = spawn_player(&mut app, GameMode::Survival);
    let (creative, _) = spawn_player(&mut app, GameMode::Creative);
    seconds(&mut app, 1.0);
    assert_eq!(stat(&app, player, "health"), MAX_HEALTH, "not before");
    set(&mut app, &[(FEET, block("lava"))]);
    seconds(&mut app, 2.0);
    let lost = MAX_HEALTH - stat(&app, player, "health");
    // Four a second, a half second's at a time: two seconds, give or take
    // a tick.
    assert!((6.0..=10.0).contains(&lost), "{lost}");
    assert_eq!(stat(&app, creative, "health"), MAX_HEALTH);

    // Out of it, no more.
    app.world_mut()
        .run_system_once(|mut world: Voxels| world.set_fluid(FEET, None))
        .unwrap();
    app.update();
    let now = stat(&app, player, "health");
    seconds(&mut app, 2.0);
    assert_eq!(stat(&app, player, "health"), now);

    // Long enough, it kills, and says how.
    set(&mut app, &[(FEET, block("lava"))]);
    client.receive();
    seconds(&mut app, 30.0);
    assert!(app.world().get::<Dead>(player).is_some());
    assert!(client.receive().iter().any(|message| matches!(
        message,
        defaria_core::net::ServerMessage::Died(how) if how == "Ada tried to swim in lava"
    )));
}

/// Lava the body doesn't reach doesn't count: a block away beside it.
#[test]
fn only_what_the_body_reaches_counts() {
    let content = fixture().clone();
    let mut app = app(content.clone());
    // Lava beside them, a block away: not touching.
    set(&mut app, &[(FEET + IVec3::X * 2, block("lava"))]);
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    seconds(&mut app, 2.0);
    assert_eq!(stat(&app, player, "health"), MAX_HEALTH);
    let found = app
        .world_mut()
        .run_system_once(
            move |shapes: WorldShapes, fluids: FluidView, bodies: Query<&Body>| {
                let body = bodies.get(player).unwrap().aabb();
                contacts(&fluids.content.clone(), &shapes, &fluids, body).len()
            },
        )
        .unwrap();
    assert_eq!(found, 0);
}

/// A solid block with `contact` hurts the player standing on it or
/// pressing against it, once however many of it they touch, and its
/// stats change theirs.
#[test]
fn a_block_burns_who_touches_it_and_changes_stats() {
    let mut content = fixture().clone();
    let magma = content.state(block("cobblestone")).block;
    content.blocks[magma].contact = Some(Contact {
        empties: None,
        damage: 2.0,
        death: "{player} was burned".into(),
        stats: vec![("fixture:hunger".into(), -3.0)],
    });
    let mut app = app(content);
    let floor = (5..12)
        .flat_map(|x| (5..12).map(move |z| (IVec3::new(x, FEET.y - 1, z), block("cobblestone"))))
        .collect::<Vec<_>>();
    set(&mut app, &floor);
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    // From just after a stat tick, two seconds are two whole ones, and
    // four hazard ticks.
    next_stat_tick(&mut app, player, "fixture:hunger");
    let health = stat(&app, player, "health");
    let hunger = stat(&app, player, "fixture:hunger");
    seconds(&mut app, 2.0);
    let lost = health - stat(&app, player, "health");
    assert!((3.5..=4.5).contains(&lost), "once, not per block: {lost}");
    let eaten = hunger - stat(&app, player, "fixture:hunger");
    // Three a second, and hunger's own drain.
    assert!((5.9..=6.3).contains(&eaten), "{eaten}");
}

/// The planet's atmosphere changes a stat where it holds, and not where
/// it doesn't. Stats change once a [`STAT_TICK`] and hazards are looked
/// at once a [`HAZARD_TICK`], each counted from when the app started, so
/// how many frames the world took to load decided where in them the
/// players came (#529): it's checked with them coming at each frame of a
/// stat tick.
#[test]
fn the_atmosphere_changes_stats_where_it_holds() {
    let frames_a_tick = (STAT_TICK / 0.05).round() as usize;
    for frames in 0..frames_a_tick {
        atmosphere_changes_stats_where_it_holds(frames);
    }
}

fn atmosphere_changes_stats_where_it_holds(frames: usize) {
    let mut content = fixture().clone();
    let planet = content.planets.first_mut().unwrap();
    planet.atmosphere = vec![
        Atmosphere {
            stat: "fixture:hunger".into(),
            rate: -10.0,
            when: defaria_core::content::hazard::AtmosphereWhen {
                below: Some(f64::from(FEET.y) + 0.5),
                ..default()
            },
        },
        Atmosphere {
            stat: "fixture:hunger".into(),
            rate: -1000.0,
            when: defaria_core::content::hazard::AtmosphereWhen {
                above: Some(1000.0),
                ..default()
            },
        },
    ];
    let mut app = app(content);
    for _ in 0..frames {
        app.update();
    }
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    let (creative, _) = spawn_player(&mut app, GameMode::Creative);
    let full = stat(&app, creative, "fixture:hunger");
    assert_eq!(full, 100.0, "{frames} frames in");
    // From just after a stat tick, two seconds are two whole ones.
    next_stat_tick(&mut app, player, "fixture:hunger");
    let before = stat(&app, player, "fixture:hunger");
    seconds(&mut app, 2.0);
    let drained = before - stat(&app, player, "fixture:hunger");
    // Ten a second, and hunger's own drain (0.05 a second); not the
    // effect high up.
    assert!(
        (19.5..=20.5).contains(&drained),
        "{frames} frames in: {drained}"
    );
    assert_eq!(
        stat(&app, creative, "fixture:hunger"),
        full,
        "{frames} frames in"
    );
}

/// Steps the app until the stat `id` of `player` changes: a stat tick,
/// for a stat with a rate of its own. Panics if a whole tick goes by
/// without one.
fn next_stat_tick(app: &mut App, player: Entity, id: &str) {
    let was = stat(app, player, id);
    for _ in 0..=(STAT_TICK / 0.05).round() as usize {
        app.update();
        if stat(app, player, id) != was {
            return;
        }
    }
    panic!("`{id}` didn't change in a stat tick");
}

/// How many kinds of contact a player at `feet` touches.
fn touching(app: &mut App, feet: DVec3) -> usize {
    app.world_mut()
        .run_system_once(move |shapes: WorldShapes, fluids: FluidView| {
            let body = Body::new(feet, defaria_core::player::SIZE, 0.0).aabb();
            contacts(&fluids.content, &shapes, &fluids, body).len()
        })
        .unwrap()
}

/// Content whose `blocks` burn.
fn burning(blocks: &[BlockState]) -> Content {
    let mut content = fixture().clone();
    for &state in blocks {
        let block = content.state(state).block;
        content.blocks[block].contact = Some(Contact {
            empties: None,
            damage: 2.0,
            death: "{player} was burned".into(),
            stats: vec![],
        });
    }
    content
}

/// What counts as touching: a plant the body is in, a wall it's pressed
/// against (not one a little way off), the halves of a voxel by their
/// own boxes, but nothing below the floor.
#[test]
fn what_the_body_touches() {
    let bottom = slab("slab(cobblestone)", "bottom");
    let top = slab("slab(cobblestone)", "top");
    let mut app = app(burning(&[
        block("daisy"),
        block("cobblestone"),
        top,
        block("lava"),
    ]));
    let on_floor = FEET.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    // Lava under the floor: no.
    set(&mut app, &[(FEET - IVec3::Y * 2, block("lava"))]);
    assert_eq!(touching(&mut app, on_floor), 0);
    // A daisy where they stand: in it.
    set(&mut app, &[(FEET, block("daisy"))]);
    assert_eq!(touching(&mut app, on_floor), 1);
    set(&mut app, &[(FEET, BlockState::AIR)]);
    // A wall to the east: pressed against it, or a little way off.
    set(&mut app, &[(FEET + IVec3::X, block("cobblestone"))]);
    let half_width = defaria_core::player::SIZE.x / 2.0;
    let against = DVec3::new(f64::from(FEET.x + 1) - half_width, on_floor.y, on_floor.z);
    assert_eq!(touching(&mut app, against), 1);
    assert_eq!(touching(&mut app, against - DVec3::X * 0.1), 0);
    set(&mut app, &[(FEET + IVec3::X, BlockState::AIR)]);
    // A double slab to stand on, of a bottom that doesn't burn and a top
    // that does: the top's.
    let floor = FEET - IVec3::Y;
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            assert!(world.set_block(floor, VoxelBlock::Halves([bottom, top])));
        })
        .unwrap();
    app.update();
    assert_eq!(touching(&mut app, on_floor), 1);
}

/// Lava falling past burns who's in it, not who stands in front of it in
/// the same block: a fall is only as thick as what falls.
#[test]
fn a_fall_burns_only_where_it_is() {
    let mut app = app(burning(&[block("lava")]));
    // A thin sheet of it against the wall to the west, two high, coming
    // over that.
    let wall = FEET - IVec3::X;
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for y in -2..2 {
                world.set(wall + IVec3::Y * y, block("stone"));
            }
            world.set(FEET - IVec3::Y, BlockState::AIR);
            let lava = VoxelFluid::of(block("lava"), FULL_FLUID / 8);
            for pos in [
                wall + IVec3::Y * 2,
                FEET + IVec3::Y * 2,
                FEET + IVec3::Y,
                FEET,
            ] {
                assert!(world.set_fluid(pos, lava));
            }
        })
        .unwrap();
    app.update();
    let half_width = defaria_core::player::SIZE.x / 2.0;
    let feet = |gap: f64| FEET.as_dvec3() + DVec3::new(half_width + gap, 0.0, 0.5);
    assert_eq!(touching(&mut app, feet(0.05)), 1, "in it");
    assert_eq!(touching(&mut app, feet(0.2)), 0, "in front of it");
}

/// A stat a hazard drains reaches none, and hurts, even one whose own
/// rate brings it back: its rate and the hazard's go together.
#[test]
fn a_drained_stat_hurts_at_none_whatever_its_own_rate() {
    let mut content = fixture().clone();
    let hunger = content
        .stats
        .iter_mut()
        .find(|stat| stat.id == "fixture:hunger")
        .unwrap();
    hunger.rate = 1.0;
    content.planets[0].atmosphere = vec![Atmosphere {
        stat: "fixture:hunger".into(),
        rate: -3.0,
        when: AtmosphereWhen::default(),
    }];
    let mut app = app(content);
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    app.world_mut()
        .get_mut::<Stats>(player)
        .unwrap()
        .get_mut("fixture:hunger")
        .unwrap()
        .value = 3.0;
    seconds(&mut app, 6.0);
    assert_eq!(stat(&app, player, "fixture:hunger"), 0.0);
    assert!(stat(&app, player, "health") < MAX_HEALTH, "starving");
}

/// And one a hazard fills reaches its most, whatever its own rate sheds.
#[test]
fn a_filled_stat_hurts_at_most_whatever_its_own_rate() {
    let mut content = defaria_core::testing::test_content(&[(
        "stats/dose.json5",
        r##"{ name: "Dose", max: 10, start: 7, color: "#9bd64a", rate: -1,
              at_most: { damage: 2 } }"##,
    )]);
    let home = (content.planets.iter_mut())
        .find(|planet| planet.id == "fixture:home")
        .unwrap();
    home.atmosphere = vec![Atmosphere {
        stat: "test:dose".into(),
        rate: 3.0,
        when: AtmosphereWhen::default(),
    }];
    let mut app = app(content);
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    seconds(&mut app, 6.0);
    assert_eq!(stat(&app, player, "test:dose"), 10.0);
    assert!(stat(&app, player, "health") < MAX_HEALTH, "irradiated");
}

/// Atmosphere effects by the rain, and by the eyes being in a fluid: not
/// the feet alone.
#[test]
fn the_atmosphere_goes_by_rain_and_being_under() {
    let mut content = fixture().clone();
    let effect = |rate, when| Atmosphere {
        stat: "fixture:hunger".into(),
        rate,
        when,
    };
    content.planets[0].atmosphere = vec![
        effect(
            -5.0,
            AtmosphereWhen {
                rain: Some([0.5, 1.0]),
                ..default()
            },
        ),
        effect(
            -20.0,
            AtmosphereWhen {
                submerged: Some(true),
                ..default()
            },
        ),
    ];
    let mut app = app(content);
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    // From just after a stat tick, a second is a whole one.
    let drained = |app: &mut App| {
        next_stat_tick(app, player, "fixture:hunger");
        let before = stat(app, player, "fixture:hunger");
        seconds(app, 1.0);
        (before - stat(app, player, "fixture:hunger")).round()
    };
    assert_eq!(drained(&mut app), 0.0, "dry");
    let rain = |rain| Weather {
        kind: None,
        rain,
        until: None,
    };
    app.insert_resource(rain(0.25));
    assert_eq!(drained(&mut app), 0.0, "drizzle");
    app.insert_resource(rain(1.0));
    assert_eq!(drained(&mut app), 5.0, "pouring");
    app.insert_resource(rain(0.0));
    set(&mut app, &[(FEET, block("water"))]);
    assert_eq!(drained(&mut app), 0.0, "wading");
    set(&mut app, &[(FEET + IVec3::Y, block("water"))]);
    assert_eq!(drained(&mut app), 20.0, "under");
}

/// Atmosphere effects by the sky light at the eyes and the time of day.
#[test]
fn the_atmosphere_goes_by_sky_light_and_time() {
    let mut content = fixture().clone();
    content.planets[0].atmosphere = vec![
        Atmosphere {
            stat: "fixture:hunger".into(),
            rate: -10.0,
            when: AtmosphereWhen {
                sky_light: Some([0, 3]),
                ..default()
            },
        },
        Atmosphere {
            stat: "fixture:hunger".into(),
            rate: -100.0,
            when: AtmosphereWhen {
                time: Some([0.4, 0.6]),
                ..default()
            },
        },
    ];
    let day = content.planets[0].sky.day.unwrap();
    let mut app = app(content);
    // Midnight: not the time the second says.
    app.insert_resource(WorldTime { ticks: 0 });
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    let drained = |app: &mut App| {
        let before = stat(app, player, "fixture:hunger");
        seconds(app, 2.0);
        before - stat(app, player, "fixture:hunger")
    };
    // In the open: neither.
    assert!(drained(&mut app) < 1.0);
    // Shut in: dark, the first.
    let mut shell = vec![];
    for x in 4..13 {
        for y in FEET.y - 1..FEET.y + 4 {
            for z in 4..13 {
                let inside = (5..12).contains(&x) && (5..12).contains(&z) && y < FEET.y + 3;
                if !inside {
                    shell.push((IVec3::new(x, y, z), block("stone")));
                }
            }
        }
    }
    set(&mut app, &shell);
    for _ in 0..20 {
        app.update();
    }
    // From just after a stat tick, two seconds are two whole ones.
    next_stat_tick(&mut app, player, "fixture:hunger");
    let roofed = drained(&mut app);
    assert!((19.5..=20.5).contains(&roofed), "{roofed}");
    // Noon: the second too.
    app.insert_resource(WorldTime { ticks: day / 2 });
    app.world_mut()
        .get_mut::<Stats>(player)
        .unwrap()
        .get_mut("fixture:hunger")
        .unwrap()
        .value = 100.0;
    assert!(drained(&mut app) > 50.0);
}

#[test]
fn a_brief_touch_burns_immediately_but_is_recoverable() {
    let mut content = fixture().clone();
    let lava = content.state(block("lava")).block;
    content.blocks[lava].contact.as_mut().unwrap().damage = 20.;
    let mut app = app(content);
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    seconds(&mut app, 1.);
    for _ in 0..2 {
        set(&mut app, &[(FEET, block("lava"))]);
        assert_eq!(stat(&app, player, "health"), MAX_HEALTH - 10.);
        app.world_mut()
            .run_system_once(|mut world: Voxels| world.set_fluid(FEET, None))
            .unwrap();
        app.update();
    }
    seconds(&mut app, 20.);
    assert_eq!(stat(&app, player, "health"), MAX_HEALTH);
}

#[test]
fn breath_depends_on_eyes_and_recovers_in_air() {
    for fluid in ["oil", "water"] {
        let mut content = defaria_core::testing::test_content(&[(
            "stats/breath.json5",
            r##"{name:"Breath",max:100,color:"#83d9e6",hide_when_full:true,at_none:{damage:2,death:"{player} drowned"}}"##,
        )]);
        let home = content
            .planets
            .iter_mut()
            .find(|p| p.id == "fixture:home")
            .unwrap();
        home.atmosphere = [(true, -2.), (false, 20.)]
            .map(|(submerged, rate)| Atmosphere {
                stat: "test:breath".into(),
                rate,
                when: AtmosphereWhen {
                    submerged: Some(submerged),
                    ..default()
                },
            })
            .into();
        let mut app = app(content);
        let (player, _) = spawn_player(&mut app, GameMode::Survival);
        let (creative, _) = spawn_player(&mut app, GameMode::Creative);
        let (beside, _) = spawn_at(
            &mut app,
            GameMode::Survival,
            FEET.as_dvec3() + DVec3::new(2.5, 0., 0.5),
        );
        set(&mut app, &[(FEET, block(fluid))]);
        seconds(&mut app, 3.);
        assert_eq!(stat(&app, player, "test:breath"), 100.);
        set(&mut app, &[(FEET + IVec3::Y, block(fluid))]);
        // Allow for the half-second hazard and one-second stat tick phases.
        seconds(&mut app, 49.);
        let remaining = stat(&app, player, "test:breath");
        assert!((1.0..=4.0).contains(&remaining), "{fluid}: {remaining}");
        assert_eq!(stat(&app, beside, "test:breath"), 100.);
        // Use the same stat map as the player file, while still submerged.
        let saved = app.world().get::<Stats>(player).unwrap().values();
        let restored = Stats::with_values(&saved, app.world().resource::<Content>());
        app.world_mut().entity_mut(player).insert(restored);
        assert_eq!(stat(&app, player, "test:breath"), remaining);
        assert_eq!(stat(&app, player, "health"), MAX_HEALTH);
        seconds(&mut app, 2.);
        assert_eq!(stat(&app, player, "test:breath"), 0.);
        assert!((94.0..=98.0).contains(&stat(&app, player, "health")));
        assert_eq!(stat(&app, creative, "test:breath"), 100.);
        app.world_mut()
            .run_system_once(|mut world: Voxels| world.set_fluid(FEET + IVec3::Y, None))
            .unwrap();
        seconds(&mut app, 4.);
        assert!(stat(&app, player, "test:breath") < 100.);
        seconds(&mut app, 2.);
        assert_eq!(stat(&app, player, "test:breath"), 100.);
        assert!(app.world().get::<Dead>(player).is_none());
        set(&mut app, &[(FEET + IVec3::Y, block(fluid))]);
        // The first dip cost a few health. Start the lethal dive at full health.
        app.world_mut()
            .get_mut::<Stats>(player)
            .unwrap()
            .health_mut()
            .value = MAX_HEALTH;
        seconds(&mut app, 75.);
        assert!((46.0..=52.0).contains(&stat(&app, player, "health")));
        seconds(&mut app, 23.);
        assert!(app.world().get::<Dead>(player).is_none());
        seconds(&mut app, 3.);
        assert!(app.world().get::<Dead>(player).is_some());
        assert_eq!(stat(&app, beside, "health"), MAX_HEALTH);
        app.world_mut()
            .get_mut::<Connection>(player)
            .unwrap()
            .set_inbox(vec![defaria_core::net::ClientMessage::Respawn]);
        app.update();
        assert!(app.world().get::<Dead>(player).is_none());
        assert_eq!(stat(&app, player, "test:breath"), 100.);
    }
}

#[test]
fn contact_holds_recovery_empty_and_restarts_it_only_for_the_exposed_player() {
    let mut app = app(fixture().clone());
    let (wet, _a) = spawn_player(&mut app, GameMode::Survival);
    let (creative, _b) = spawn_player(&mut app, GameMode::Creative);
    let (other, _c) = spawn_at(
        &mut app,
        GameMode::Survival,
        FEET.as_dvec3() + DVec3::new(2.5, 0., 0.5),
    );
    for entity in [wet, other] {
        app.world_mut()
            .get_mut::<Stats>(entity)
            .unwrap()
            .health_mut()
            .value = 60.;
    }
    let recovery = "fixture:recovery";
    set(
        &mut app,
        &[(FEET, block("oil")), (FEET + IVec3::X * 2, block("water"))],
    );
    assert_eq!(stat(&app, wet, recovery), 0.);
    seconds(&mut app, 12.);
    assert_eq!(stat(&app, wet, recovery), 0.);
    assert_eq!(stat(&app, wet, "health"), 60.);
    assert_eq!(
        app.world().get::<Stats>(wet).unwrap().health_stat().max,
        MAX_HEALTH
    );
    assert_eq!(stat(&app, creative, recovery), 10.);
    assert_eq!(stat(&app, other, recovery), 10.);
    assert!(stat(&app, other, "health") > 60.);
    let leave = |app: &mut App| {
        app.world_mut()
            .run_system_once(|mut world: Voxels| world.set_fluid(FEET, None))
            .unwrap();
    };
    leave(&mut app);
    seconds(&mut app, 8.);
    assert_eq!(stat(&app, wet, recovery), 8.);
    set(&mut app, &[(FEET, block("oil"))]);
    assert_eq!(stat(&app, wet, recovery), 0.);
    leave(&mut app);
    seconds(&mut app, 9.);
    assert_eq!(stat(&app, wet, recovery), 9.);
    assert_eq!(stat(&app, wet, "health"), 60.);
    seconds(&mut app, 2.);
    assert_eq!(stat(&app, wet, recovery), 10.);
    assert!(stat(&app, wet, "health") > 60.);
}

#[test]
fn awaiting_a_refuge_does_not_take_contact_damage() {
    let mut app = app(fixture().clone());
    let (player, _client) = spawn_player(&mut app, GameMode::Survival);
    app.world_mut()
        .entity_mut(player)
        .insert(crate::respawn_point::CheckAir::Leaving);
    set(&mut app, &[(FEET, block("lava"))]);
    seconds(&mut app, 6.);
    assert_eq!(stat(&app, player, "health"), MAX_HEALTH);
}

#[test]
fn sustained_exposure_exhausts_warmth_without_damage_then_recovers() {
    let mut content = fixture().clone();
    let id = "fixture:warmth";
    content.planets[0].atmosphere = vec![Atmosphere {
        stat: id.into(),
        rate: -5.5,
        when: AtmosphereWhen {
            // Isolate the duration and recovery from varying fixture
            // skylight. The Home scenario exercises the full predicate.
            rain: Some([0.8, 1.]),
            ..default()
        },
    }];
    let mut app = app(content);
    app.insert_resource(WorldTime { ticks: 0 });
    let (player, _link) = spawn_player(&mut app, GameMode::Survival);
    let (creative, _other) = spawn_player(&mut app, GameMode::Creative);
    let rain = |rain| Weather {
        kind: None,
        rain,
        until: None,
    };
    app.insert_resource(rain(0.7));
    seconds(&mut app, 5.);
    assert_eq!(stat(&app, player, id), 100.);
    app.insert_resource(rain(1.));
    seconds(&mut app, 145.);
    assert!(stat(&app, player, id) > 25.);
    seconds(&mut app, 12.);
    assert!(stat(&app, player, id) < 25.);
    seconds(&mut app, 100.);
    assert_eq!(stat(&app, player, id), 0.);
    assert_eq!(stat(&app, creative, id), 100.);
    assert_eq!(stat(&app, player, "health"), MAX_HEALTH);
    app.insert_resource(rain(0.));
    seconds(&mut app, 7.);
    assert!(stat(&app, player, id) > 25.);
    seconds(&mut app, 16.);
    assert_eq!(stat(&app, player, id), 100.);
}
