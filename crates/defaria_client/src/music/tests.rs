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
    playable(music(), &around)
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
