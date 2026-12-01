use std::time::Duration;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use defaria_core::{
    content::{BlockState, block, fixture, hazard::Atmosphere},
    net::{ClientLink, link},
    player::{Look, player},
    stats::MAX_HEALTH,
    world::Voxels,
};

use super::*;
use crate::{
    server::{Connection, PlayerInputs},
    stats::StatsPlugin,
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
    let (client, server) = link();
    let feet = FEET.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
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

/// Health lost over two seconds by a player in survival and one in
/// creative.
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

/// Fluid below the body doesn't count: lava under a slab of floor, or a
/// film too thin to reach.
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
    let hunger = stat(&app, player, "fixture:hunger");
    seconds(&mut app, 2.0);
    let lost = MAX_HEALTH - stat(&app, player, "health");
    assert!((3.0..=5.0).contains(&lost), "once, not per block: {lost}");
    let eaten = hunger - stat(&app, player, "fixture:hunger");
    // Three a second, and hunger's own drain.
    assert!((4.5..=8.0).contains(&eaten), "{eaten}");
}

/// The planet's atmosphere changes a stat where it holds, and not where
/// it doesn't.
#[test]
fn the_atmosphere_changes_stats_where_it_holds() {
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
    let (player, _) = spawn_player(&mut app, GameMode::Survival);
    let (creative, _) = spawn_player(&mut app, GameMode::Creative);
    let before = stat(&app, player, "fixture:hunger");
    seconds(&mut app, 2.0);
    let drained = before - stat(&app, player, "fixture:hunger");
    // Ten a second, and hunger's own drain; not the effect high up.
    assert!((15.0..=25.0).contains(&drained), "{drained}");
    assert_eq!(stat(&app, creative, "fixture:hunger"), before);
}
