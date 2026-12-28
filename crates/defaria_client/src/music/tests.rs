//! Music: which tracks may play where, and when they play. There's no
//! audio in tests, so a track ends as it starts, and they read the
//! [`SoundLog`].

use std::time::Duration;

use bevy::state::app::StatesPlugin;

use super::*;
use crate::{settings::SettingsPlugin, sky::SkyClock, sound::SoundPlugin};
use defaria_core::{
    content::fixture,
    light::{ChunkLight, Light, SKY},
    player::LocalPlayer,
    testing::{chunk_app, insert_chunk},
    world::Chunk,
};

fn music() -> &'static Music {
    fixture().planet().unwrap().music.as_ref().unwrap()
}

fn tunes(around: Surroundings) -> Vec<String> {
    let content = fixture();
    playable(music(), &around, None)
        .into_iter()
        .map(|i| content.sounds[music().tracks[i].sound as usize].id.clone())
        .collect()
}

/// The fixture's tracks play by their `when`: the day tune in the open
/// by day, the night tune in the open by night (through midnight), the
/// deep tune under cover whatever the time, and nothing where the sky
/// light isn't known.
#[test]
fn tracks_play_where_their_when_holds() {
    let at = |sky_light, time| Surroundings {
        feet: 64.0,
        sky_light,
        time,
        ..default()
    };
    assert_eq!(tunes(at(Some(15), 0.5)), ["fixture:day_tune"]);
    assert_eq!(tunes(at(Some(15), 0.9)), ["fixture:night_tune"]);
    assert_eq!(tunes(at(Some(12), 0.1)), ["fixture:night_tune"]);
    assert_eq!(tunes(at(Some(3), 0.5)), ["fixture:deep_tune"]);
    assert_eq!(tunes(at(Some(0), 0.9)), ["fixture:deep_tune"]);
    assert!(tunes(at(None, 0.5)).is_empty());
    assert_eq!(music().silence, (2.0, 4.0));
    assert_eq!(first_silence((120.0, 360.0)), (20.0, 60.0));
}

/// A world with the player standing in a chunk lit by `sky` sky light,
/// at noon, with music at `volume`.
fn app(sky: u8, volume: f32) -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(100));
    app.add_plugins(StatesPlugin)
        .insert_state(GameState::Playing)
        .add_message::<crate::net::FromServer>()
        .add_plugins((SettingsPlugin, SoundPlugin, MusicPlugin));
    let planet = fixture().planet().unwrap();
    let noon = planet.sky.next(0, 0.5);
    app.insert_resource(SkyClock {
        ticks: noon as f64,
        heard: Some(noon),
    });
    app.world_mut().resource_mut::<PlayerSettings>().0.music = volume;
    let mut light = Light::default();
    light.set(SKY, sky);
    insert_chunk(
        &mut app,
        IVec3::ZERO,
        (Chunk::default(), ChunkLight::uniform(light)),
    );
    app.world_mut()
        .spawn((LocalPlayer, Transform::from_xyz(8.0, 2.0, 8.0)));
    app.world_mut().spawn((
        FlyCamera::default(),
        GlobalTransform::from_xyz(8.0, 3.6, 8.0),
    ));
    app.update();
    app
}

fn played(app: &App, id: &str) -> usize {
    app.world().resource::<SoundLog>().count(id)
}

/// Seconds of the game, a tenth at a time.
fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds * 10.0).round() as usize {
        app.update();
    }
}

/// Bevy starts queued audio after propagation. A delayed start would
/// leave no sink for a volume change on the next frame.
#[test]
fn music_is_queued_before_audio_playback() {
    let mut app = app(15, 0.5);
    app.world_mut().resource_mut::<MusicPlayer>().quiet_until = Some(0.0);
    app.add_systems(
        PostUpdate,
        (|log: Res<SoundLog>| assert_eq!(log.count("fixture:day_tune"), 1))
            .in_set(TransformSystems::Propagate),
    );
    app.update();
}

/// Into a world, quiet first (a sixth to a half of the shortest silence,
/// so under a second here); then a track that may play; then a silence
/// of 2 to 4 seconds between each and the next: in 20 seconds, at most
/// 7 tracks and at least 4, all the day tune.
#[test]
fn tracks_play_with_silences_between() {
    let mut app = app(15, 0.5);
    assert_eq!(played(&app, "fixture:day_tune"), 0);
    // The first, soon: within a second and a frame.
    let mut waited = 0;
    while played(&app, "fixture:day_tune") == 0 {
        assert!(waited < 11, "no track after {waited} tenths");
        run(&mut app, 0.1);
        waited += 1;
    }
    // Then quiet for at least the shortest silence.
    run(&mut app, 1.9);
    assert_eq!(played(&app, "fixture:day_tune"), 1, "then quiet");
    run(&mut app, 18.0 - waited as f32 / 10.0);
    let tracks = played(&app, "fixture:day_tune");
    assert!((4..=7).contains(&tracks), "{tracks} tracks in 20 seconds");
    let log = app.world().resource::<SoundLog>().total().clone();
    assert_eq!(log.len(), 1, "{log:?}");
}

/// Under cover, the deep tune; with the music volume at 0, nothing.
#[test]
fn where_and_how_loud_say_what_plays() {
    let mut covered = app(2, 0.5);
    run(&mut covered, 5.0);
    assert!(played(&covered, "fixture:deep_tune") >= 1);
    assert_eq!(played(&covered, "fixture:day_tune"), 0);

    let mut muted = app(15, 0.0);
    run(&mut muted, 20.0);
    assert!(muted.world().resource::<SoundLog>().total().is_empty());
}

/// Out of the world, nothing plays, and coming back starts quiet again.
#[test]
fn music_waits_for_a_world() {
    let mut app = app(15, 0.5);
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Menu);
    run(&mut app, 10.0);
    assert_eq!(played(&app, "fixture:day_tune"), 0);
    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Playing);
    app.update();
    assert_eq!(played(&app, "fixture:day_tune"), 0, "quiet first");
    run(&mut app, 1.2);
    assert_eq!(played(&app, "fixture:day_tune"), 1);
}

/// A track plays at its sound's volume times the music volume and the
/// overall volume: turning either down turns it down.
#[test]
fn tracks_play_under_both_volumes() {
    let settings = |volume, music| defaria_core::settings::Settings {
        volume,
        music,
        ..Default::default()
    };
    assert_eq!(track_volume(0.8, &settings(1.0, 0.5)), 0.4);
    assert_eq!(track_volume(0.8, &settings(0.5, 0.5)), 0.2);
    assert_eq!(track_volume(0.8, &settings(0.0, 1.0)), 0.0);
}

/// The shipped playlist has exactly one choice in each region on both
/// sides of sunrise and sunset, including midnight and underground.
#[test]
fn first_planet_has_one_track_per_region_and_time() {
    let content = Content::load(defaria_core::content::MODS_DIR);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let music = content.planet().unwrap().music.as_ref().unwrap();
    assert_eq!(music.silence, (120.0, 360.0));
    for (biome, theme) in [
        ("defaria:cool_upland", "lush_forest"),
        ("defaria:meadow", "glowing_meadow"),
        ("defaria:ancient_valleys", "ancient_valleys"),
        ("defaria:v6/cool_upland", "lush_forest"),
        ("defaria:v6/meadow", "glowing_meadow"),
        ("defaria:v6/ancient_valleys", "ancient_valleys"),
    ] {
        for (time, phase) in [
            (0.0, "night"),
            (0.249, "night"),
            (0.25, "day"),
            (0.749, "day"),
            (0.75, "night"),
            (0.99, "night"),
        ] {
            let around = Surroundings { time, ..default() };
            let choices = playable(music, &around, Some(biome));
            assert_eq!(choices.len(), 1, "{biome} at {time}");
            let track = &music.tracks[choices[0]];
            assert_eq!(
                content.sounds[track.sound as usize].id,
                format!("defaria:music/{theme}_{phase}")
            );
        }
    }
    for absent in [None, Some("other:meadow")] {
        assert!(playable(music, &Surroundings::default(), absent).is_empty());
    }
}

/// A stale location from another planet can't start a tune. Receiving
/// the right one during a retry waits, as does crossing mid-track.
#[test]
fn a_new_region_is_sampled_only_after_the_track_and_the_silence() {
    let mut app = app(15, 0.5);
    let world = app.world_mut();
    world
        .resource_mut::<Content>()
        .set_planet("fixture:varied")
        .unwrap();
    let local = world
        .query_filtered::<Entity, With<LocalPlayer>>()
        .single(world)
        .unwrap();
    let region = |planet: &str, id: &str| Region {
        planet: planet.into(),
        id: id.into(),
        name: "Same label".into(),
    };
    world
        .entity_mut(local)
        .insert(region("fixture:home", "fixture:grassland"));
    run(&mut app, 1.2);
    let retry = app.world().resource::<MusicPlayer>().quiet_until.unwrap();
    assert!((15.0..=16.1).contains(&retry));
    app.world_mut()
        .entity_mut(local)
        .insert(region("fixture:varied", "fixture:wetlands"));
    run(&mut app, 13.9);
    assert!(app.world().resource::<SoundLog>().total().is_empty());
    run(&mut app, 1.2);
    assert_eq!(played(&app, "fixture:day_tune"), 1);

    // Stand in for a real audio entity, which Bevy despawns at the end.
    let world = app.world_mut();
    let track = world.spawn(MusicTrack { volume: 1.0 }).id();
    world.resource_mut::<MusicPlayer>().playing = Some(Some(track));
    world
        .entity_mut(local)
        .insert(region("fixture:varied", "fixture:desert"));
    world.resource_mut::<SkyClock>().ticks = 0.0;
    run(&mut app, 6.0);
    assert_eq!(
        app.world().resource::<MusicPlayer>().playing,
        Some(Some(track))
    );
    assert_eq!(played(&app, "fixture:night_tune"), 0);
    app.world_mut().despawn(track);
    run(&mut app, 2.0);
    assert_eq!(played(&app, "fixture:night_tune"), 0);
    // By the next start it's day again, in the desert.
    let noon = app
        .world()
        .resource::<Content>()
        .planet()
        .unwrap()
        .sky
        .next(0, 0.5);
    app.world_mut().resource_mut::<SkyClock>().ticks = noon as f64;
    run(&mut app, 2.3);
    assert_eq!(played(&app, "fixture:deep_tune"), 1);
    assert_eq!(played(&app, "fixture:day_tune"), 1);
}
