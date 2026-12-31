use std::time::Duration;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use defaria_core::{
    block_edit::Hit,
    content::{BlockState, block, fixture},
    game_mode::GameMode,
    net::{ClientLink, ClientMessage, link},
    physics::Body,
    player::{player, start_pose},
    use_action::{Use, UseActionPlugin},
    world::KeptVoxel,
};

use super::*;
use crate::{
    server::PlayerInputs,
    spawn::SpawnPlugin,
    stats::{Dead, StatsPlugin, set_health},
    testing::world_app,
};

/// Where the tests' respawn block stands, on a stone floor.
const POINT: IVec3 = IVec3::new(8, 31, 8);

fn app() -> App {
    let mut app = world_app(fixture().clone())
        .plugins((
            UseActionPlugin,
            StatsPlugin,
            SpawnPlugin,
            RespawnPointPlugin,
        ))
        .resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .build();
    let mut voxels = vec![];
    for y in POINT.y - 1..POINT.y + 10 {
        for x in 6..11 {
            for z in 6..11 {
                let state = if y == POINT.y - 1 {
                    block("stone")
                } else {
                    BlockState::AIR
                };
                voxels.push((IVec3::new(x, y, z), state));
            }
        }
    }
    voxels.push((POINT, block("bedroll")));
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

fn spawn_player(app: &mut App) -> (Entity, ClientLink) {
    let (client, server) = link();
    let feet = POINT.as_dvec3() + DVec3::new(1.5, 0.0, 0.5);
    let player = app
        .world_mut()
        .spawn((
            Name::new("Ada"),
            player(feet, Look::default()),
            GameMode::Survival,
            Connection::new(server),
            PlayerInputs::new(true),
        ))
        .id();
    app.update();
    (player, client)
}

fn use_block(app: &mut App, player: Entity, pos: IVec3, sneak: bool) {
    app.world_mut()
        .entity_mut(player)
        .insert(UseAction(Some(Use {
            eyes: Transform::default().into(),
            target: Some(Hit {
                block: pos,
                normal: IVec3::Y,
                shape_box: 0,
                at: Vec3::new(0.5, 1.0, 0.5),
            }),
            sneak,
            on_item: false,
        })));
    app.update();
}

fn told(client: &mut ClientLink, text: &str) -> bool {
    (client.receive().iter())
        .any(|message| matches!(message, ServerMessage::Chat(line) if line.text.contains(text)))
}

/// Kills the player and has them ask to respawn, then steps a while.
fn die_and_respawn(app: &mut App, player: Entity) {
    set_health(app.world_mut(), player, 0.0).unwrap();
    app.update();
    assert!(app.world().get::<Dead>(player).is_some());
    app.world_mut()
        .get_mut::<Connection>(player)
        .unwrap()
        .set_inbox(vec![ClientMessage::Respawn]);
    app.update();
    app.world_mut()
        .get_mut::<Connection>(player)
        .unwrap()
        .set_inbox(vec![]);
    for _ in 0..10 {
        app.update();
    }
}

#[test]
fn using_the_block_sets_the_respawn_point_and_respawning_comes_back_to_it() {
    let mut app = app();
    let (player, mut client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, false);
    assert_eq!(
        app.world().get::<RespawnPoint>(player),
        Some(&RespawnPoint(POINT))
    );
    assert!(
        app.world().get::<UseAction>(player).unwrap().0.is_none(),
        "claimed"
    );
    assert!(told(&mut client, "Respawn point set"));
    use_block(&mut app, player, POINT, false);
    assert!(told(&mut client, "already"));

    die_and_respawn(&mut app, player);
    let world = app.world();
    assert!(world.get::<Dead>(player).is_none());
    assert!(
        world.get::<CheckingRespawnPoint>(player).is_none(),
        "checked"
    );
    assert!(
        world.get::<PlaceOnGround>(player).is_none(),
        "on the ground"
    );
    let feet = world.get::<Body>(player).unwrap().position;
    // On the bedroll, 3/16 high.
    assert_eq!(
        feet,
        POINT.as_dvec3() + DVec3::new(0.5, 0.1875, 0.5),
        "on top of it"
    );
    assert_eq!(
        world.get::<RespawnPoint>(player),
        Some(&RespawnPoint(POINT))
    );
}

#[test]
fn sneaking_or_other_blocks_dont_set_it() {
    let mut app = app();
    let (player, _client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, true);
    assert!(app.world().get::<RespawnPoint>(player).is_none());
    use_block(&mut app, player, POINT - IVec3::Y, false);
    assert!(app.world().get::<RespawnPoint>(player).is_none());
    assert!(
        app.world().get::<UseAction>(player).unwrap().0.is_some(),
        "left for placing"
    );
}

#[test]
fn a_point_whose_block_is_gone_is_forgotten_for_the_start() {
    let mut app = app();
    let (player, mut client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, false);
    set(&mut app, &[(POINT, BlockState::AIR)]);
    client.receive();
    die_and_respawn(&mut app, player);
    let world = app.world();
    assert!(world.get::<RespawnPoint>(player).is_none(), "forgotten");
    assert!(world.get::<CheckingRespawnPoint>(player).is_none());
    let (start, _) = start_pose();
    let feet = world.get::<Body>(player).unwrap().position;
    assert_eq!(feet.xz(), start.xz(), "where players start");
    assert!(told(&mut client, "respawn point is gone"));
}

/// While the block's mod is gone they come back at the start, but it's
/// still their point.
#[test]
fn a_point_no_mod_defines_is_kept() {
    let mut app = app();
    let (player, mut client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, false);
    set(&mut app, &[(POINT, BlockState::AIR)]);
    app.world_mut()
        .run_system_once(|map: Res<ChunkMap>, mut chunks: Query<&mut Chunk>| {
            let (coord, local) = ChunkCoord::split(POINT);
            let missing = KeptVoxel {
                block: vec!["gone:bedroll".into()],
                ..default()
            };
            let mut chunk = chunks.get_mut(map.get(coord).unwrap()).unwrap();
            chunk.keep_at(local, missing);
        })
        .unwrap();
    client.receive();
    die_and_respawn(&mut app, player);
    let world = app.world();
    assert_eq!(world.get(player), Some(&RespawnPoint(POINT)));
    assert!(world.get::<CheckingRespawnPoint>(player).is_none());
    let feet = world.get::<Body>(player).unwrap().position;
    assert_eq!(feet.xz(), start_pose().0.xz(), "where players start");
    assert!(told(&mut client, "from a mod that isn't loaded"));
}

#[test]
fn a_player_with_no_point_respawns_at_the_start() {
    let mut app = app();
    let (player, _client) = spawn_player(&mut app);
    die_and_respawn(&mut app, player);
    let (start, _) = start_pose();
    let feet = app.world().get::<Body>(player).unwrap().position;
    assert_eq!(feet.xz(), start.xz());
}

/// In a room two blocks high, they come back on the bedroll, not on the
/// roof above it.
#[test]
fn a_low_ceiling_still_respawns_them_on_it() {
    let mut app = app();
    let ceiling = (6..11)
        .flat_map(|x| (6..11).map(move |z| (IVec3::new(x, POINT.y + 2, z), block("stone"))))
        .collect::<Vec<_>>();
    set(&mut app, &ceiling);
    let (player, _client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, false);
    die_and_respawn(&mut app, player);
    let feet = app.world().get::<Body>(player).unwrap().position;
    assert_eq!(feet, POINT.as_dvec3() + DVec3::new(0.5, 0.1875, 0.5));
}

/// A player put somewhere else while their point is checked (a `tp`)
/// stays there.
#[test]
fn a_player_moved_meanwhile_stays_where_they_were_put() {
    let mut app = app();
    let (player, _client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, false);
    let elsewhere = POINT.as_dvec3() + DVec3::new(2.5, 3.0, 0.5);
    let mut entity = app.world_mut().entity_mut(player);
    entity.insert((CheckingRespawnPoint, CheckAir::Bed, PlaceOnGround));
    crate::spawn::put_player(&mut entity, elsewhere, true, None);
    app.update();
    let world = app.world();
    assert!(world.get::<CheckingRespawnPoint>(player).is_none());
    assert!(world.get::<CheckAir>(player).is_none());
    assert_eq!(world.get::<Body>(player).unwrap().position, elsewhere);
}

#[test]
fn flooded_eyes_skip_the_bed_until_the_water_is_gone() {
    let mut app = app();
    let (player, mut client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, false);
    // A bedroll is only 3/16 high. Using the block top would test a block too high.
    // Keep the fallback on the loaded test floor. This app has a fixed
    // chunk loader, so the real start would still be awaiting placement.
    let fallback = POINT.as_dvec3() + DVec3::new(2.5, 0., 0.5);
    app.insert_resource(crate::spawn::Start {
        feet: fallback,
        look: default(),
    });
    let eyes = POINT + IVec3::Y;
    set(&mut app, &[(eyes, block("water"))]);
    die_and_respawn(&mut app, player);
    assert!(told(&mut client, "No air"));
    assert_eq!(
        app.world().get::<RespawnPoint>(player),
        Some(&RespawnPoint(POINT))
    );
    assert_eq!(app.world().get::<Body>(player).unwrap().position, fallback);
    assert!(app.world().get::<CheckAir>(player).is_none());
    assert!(app.world().get::<Dead>(player).is_none());
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set_fluid(eyes, None))
        .unwrap();
    die_and_respawn(&mut app, player);
    assert_eq!(
        app.world().get::<Body>(player).unwrap().position.y,
        POINT.y as f64 + 0.1875
    );
}

#[test]
fn no_air_anywhere_waits_for_retry_without_another_death() {
    use defaria_core::{content::hazard::Atmosphere, weather::Weather};
    let mut app = app();
    let (player, _client) = spawn_player(&mut app);
    use_block(&mut app, player, POINT, false);
    let mut content = app.world_mut().resource_mut::<Content>();
    let stat = &mut content.stats[0];
    stat.breath = true;
    stat.rate = 0.;
    let id = stat.id.clone();
    let planet = content
        .planets
        .iter_mut()
        .find(|p| p.id == "fixture:home")
        .unwrap();
    planet.atmosphere = vec![Atmosphere {
        stat: id,
        rate: -1.,
        when: defaria_core::content::hazard::AtmosphereWhen {
            rain: Some([0.5, 1.]),
            ..default()
        },
    }];
    app.insert_resource(Weather {
        kind: None,
        rain: 1.,
        ..default()
    });
    app.insert_resource(crate::spawn::Start {
        feet: POINT.as_dvec3() + DVec3::new(2.5, 2., 0.5),
        look: default(),
    });
    #[derive(Resource, Default)]
    struct Deaths(usize);
    app.init_resource::<Deaths>().add_systems(
        Last,
        |mut deaths: ResMut<Deaths>, mut events: MessageReader<crate::stats::PlayerDied>| {
            deaths.0 += events.read().count()
        },
    );
    die_and_respawn(&mut app, player);
    for _ in 0..30 {
        app.update();
        assert!(app.world().get::<Dead>(player).is_some());
        assert_eq!(app.world().resource::<Deaths>().0, 1);
    }
    app.world_mut().resource_mut::<Weather>().rain = 0.;
    app.world_mut()
        .get_mut::<Connection>(player)
        .unwrap()
        .set_inbox(vec![ClientMessage::Respawn]);
    app.update();
    assert!(app.world().get::<Dead>(player).is_none());
    assert_eq!(
        app.world().get::<Body>(player).unwrap().position.xz(),
        RespawnPoint(POINT).feet().xz()
    );
}

#[test]
fn a_fluid_surface_is_not_safe_ground_even_with_dry_eyes() {
    let mut app = app();
    let (player, _client) = spawn_player(&mut app);
    set(&mut app, &[(POINT + IVec3::X * 2, block("lava"))]);
    app.insert_resource(crate::spawn::Start {
        feet: POINT.as_dvec3() + DVec3::new(2.5, 2., 0.5),
        look: default(),
    });
    die_and_respawn(&mut app, player);
    assert!(app.world().get::<Dead>(player).is_some());
}
