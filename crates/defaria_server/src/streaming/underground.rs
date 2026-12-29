//! A player's box of chunks widens while its eyes are underground.
//!
//! Below the land only the box around the player is loaded (see
//! `streaming`), so underground the client's fog closes in to it. The box
//! is [`StreamingSettings::radius`] wide under the sky, where the land is
//! what's seen, and [`StreamingSettings::underground`] wide with the eyes
//! underground (`light::underground`, the fog's own rule, at the player's
//! eyes as they are), so caves have
//! room to be seen across without every player loading that much rock all
//! the time. It narrows again once the eyes have been under the sky for
//! [`LINGER_SECONDS`], so walking in and out of a cave's mouth doesn't load
//! and unload the ring between the two each time.

use bevy::prelude::*;

use super::ChunkLoader;
use defaria_core::{light::Underground, player::Eyes};

#[cfg(doc)]
use defaria_core::streaming::StreamingSettings;

/// How long the eyes are under the sky before a player's box narrows
/// again, in seconds.
pub const LINGER_SECONDS: f32 = 5.0;

/// Widens players' boxes underground. The game's server adds it; tests of
/// streaming that don't want it leave it out.
pub struct UndergroundPlugin;

impl Plugin for UndergroundPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(time_players_loaders)
            .add_systems(Update, follow_the_eyes.before(super::PlanChunks));
    }
}

/// On a player's loader: how long its eyes have been under the sky.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct UnderTheSky(pub f32);

/// Players' loaders (those of the settings' reach) get an [`UnderTheSky`].
fn time_players_loaders(
    add: On<Add<ChunkLoader>>,
    loaders: Query<&ChunkLoader>,
    mut commands: Commands,
) {
    if loaders
        .get(add.entity)
        .is_ok_and(|loader| loader.reach.is_none())
    {
        commands.entity(add.entity).insert(UnderTheSky::default());
    }
}

/// Marks each player's loader underground while its eyes are, and for
/// [`LINGER_SECONDS`] after.
fn follow_the_eyes(
    time: Res<Time>,
    underground: Underground,
    players: Query<Eyes>,
    mut loaders: Query<(
        &GlobalTransform,
        Option<&ChildOf>,
        &mut ChunkLoader,
        &mut UnderTheSky,
    )>,
) {
    for (transform, parent, mut loader, mut under_the_sky) in &mut loaders {
        // The player's eyes as they are (lower sneaking or swimming), as
        // the client's fog goes by; else where the loader is.
        let eyes = parent
            .and_then(|parent| players.get(parent.parent()).ok())
            .map_or(transform.translation().as_dvec3(), |eyes| {
                eyes.transform().translation
            });
        let below = underground.at(eyes.floor().as_ivec3());
        under_the_sky.0 = match below {
            true => 0.0,
            false => under_the_sky.0 + time.delta_secs(),
        };
        let wide = below || (loader.underground && under_the_sky.0 < LINGER_SECONDS);
        if loader.underground != wide {
            loader.underground = wide;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use defaria_core::{
        content::fixture,
        light::{ChunkLight, Light},
        player::{EYE_HEIGHT, Player},
        streaming::StreamingSettings,
        testing::insert_chunk,
        world::{Chunk, ChunkCoord, ChunkMap, WorldPlugin},
    };

    /// A player's loader at chunk (0, 0, 0)'s middle, whose light is
    /// `sky`, and a patch's beside it.
    fn app(sky: u8) -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, WorldPlugin))
            .insert_resource(fixture().clone())
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_plugins(UndergroundPlugin);
        app.configure_sets(Update, super::super::PlanChunks);
        let light = ChunkLight::uniform(Light::new(sky, [0; 3]));
        insert_chunk(&mut app, IVec3::ZERO, (Chunk::default(), light));
        let player = app
            .world_mut()
            .spawn((ChunkLoader::default(), Transform::from_xyz(8.0, 8.0, 8.0)))
            .id();
        let patch = app
            .world_mut()
            .spawn((
                ChunkLoader::patch(StreamingSettings::default().reach()),
                Transform::from_xyz(8.0, 8.0, 8.0),
            ))
            .id();
        app.update();
        (app, player, patch)
    }

    fn set_sky(app: &mut App, sky: u8) {
        let entity = app
            .world()
            .resource::<ChunkMap>()
            .get(ChunkCoord(IVec3::ZERO))
            .unwrap();
        let light = ChunkLight::uniform(Light::new(sky, [0; 3]));
        app.world_mut().entity_mut(entity).insert(light);
    }

    fn underground_at(app: &App, loader: Entity) -> bool {
        app.world().get::<ChunkLoader>(loader).unwrap().underground
    }

    /// A player's loader is underground at once where no sky reaches its
    /// eyes, and widens its reach; under the sky again, it stays so for
    /// [`LINGER_SECONDS`], then narrows. A patch is never underground.
    #[test]
    fn a_players_box_widens_underground_and_narrows_after() {
        let (mut app, player, patch) = app(15);
        assert!(!underground_at(&app, player));
        set_sky(&mut app, 0);
        app.update();
        assert!(underground_at(&app, player));
        assert!(!underground_at(&app, patch));
        let settings = StreamingSettings::default();
        let loader = *app.world().get::<ChunkLoader>(player).unwrap();
        assert_eq!(loader.reach_with(&settings), settings.reach_underground());
        assert!(settings.reach_underground().radius > settings.reach().radius);

        set_sky(&mut app, 15);
        let frames = (LINGER_SECONDS / 0.1) as usize;
        for _ in 0..frames - 2 {
            app.update();
        }
        assert!(underground_at(&app, player), "lingers");
        for _ in 0..4 {
            app.update();
        }
        assert!(!underground_at(&app, player));
        let loader = *app.world().get::<ChunkLoader>(player).unwrap();
        assert_eq!(loader.reach_with(&settings), settings.reach());
    }

    /// A player's loader goes by where the player's eyes are as drawn
    /// (lower sneaking or swimming, as the client's fog does), not by where
    /// the loader is, at standing eye height.
    #[test]
    fn a_players_loader_goes_by_its_eyes() {
        let (mut app, _, _) = app(0);
        // The chunk above lit, the one below (the eyes, crouched) dark.
        let lit = ChunkLight::uniform(Light::new(15, [0; 3]));
        insert_chunk(&mut app, IVec3::Y, (Chunk::default(), lit));
        let player = |eye_height: f64| Player {
            drawn_eye_height: eye_height,
            ..Player::default()
        };
        let feet = Transform::from_xyz(8.0, 15.0, 8.0);
        let crouched = app.world_mut().spawn((player(0.5), feet)).id();
        let standing = app.world_mut().spawn((player(EYE_HEIGHT), feet)).id();
        let loaders = [crouched, standing].map(|player| {
            app.world_mut()
                .spawn((
                    ChunkLoader::default(),
                    Transform::from_xyz(0.0, EYE_HEIGHT as f32, 0.0),
                    ChildOf(player),
                ))
                .id()
        });
        for _ in 0..3 {
            app.update();
        }
        assert!(underground_at(&app, loaders[0]), "the eyes in the dark");
        assert!(!underground_at(&app, loaders[1]), "the eyes under the sky");
    }

    /// Where the light isn't known (the chunk not loaded), it isn't
    /// underground, however dark the chunks loaded are.
    #[test]
    fn not_underground_where_the_light_isnt_known() {
        let (mut app, player, _) = app(15);
        app.world_mut()
            .entity_mut(player)
            .insert(Transform::from_xyz(8.0, 100.0, 8.0));
        // Its global transform follows at the end of the frame.
        app.update();
        set_sky(&mut app, 0);
        for _ in 0..3 {
            app.update();
        }
        assert!(!underground_at(&app, player));
    }
}
