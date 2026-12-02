//! Music: now and then a track from the planet's `music`
//! (`defaria_core::content::Music`), with silence between.
//!
//! Playing a world, the first track comes after a shorter quiet (a sixth
//! to a half of the planet's shortest silence, [`first_silence`]); after
//! each, a silence of the planet's `silence` (picked at random in its
//! range). When a silence ends, one of the
//! tracks whose `when` holds for the local player (how high its feet
//! are, the sky light at its eyes, the time of day) plays, picked at
//! random; with none, the silence goes on and it looks again after
//! [`RETRY_SECONDS`]. A track plays to its end wherever the player goes.
//!
//! A track plays as it is (not from a place, and at its own pitch: its
//! sound's `pitch` isn't used), at its sound's volume times the player's
//! music volume (`settings`) and the overall volume. The
//! music volume at 0 plays nothing. Every track counts in the
//! [`SoundLog`] by its sound's id as it starts, whether or not there's
//! audio to play it on: headless runs and tests have none, so there a
//! track ends as it starts.

use bevy::{audio::Volume, prelude::*};

use crate::{
    fly_camera::FlyCamera,
    particles::Dice,
    session::GameState,
    settings::PlayerSettings,
    sound::{SoundFiles, SoundLog},
};
use defaria_core::{
    content::{Content, Music},
    light::{ChunkLight, SKY},
    player::LocalPlayer,
    world::{ChunkCoord, ChunkMap},
};

/// Seconds of quiet, at least and at most, before the first track in a
/// world, for music whose silences are `silence`.
pub fn first_silence(silence: (f32, f32)) -> (f32, f32) {
    (silence.0 / 6.0, silence.0 / 2.0)
}
/// Seconds before it looks again for a track to play, when none could.
pub const RETRY_SECONDS: f32 = 15.0;

pub struct MusicPlugin;

impl Plugin for MusicPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<MusicTrack>()
            .init_resource::<MusicPlayer>()
            .add_systems(OnEnter(GameState::Playing), start_quiet)
            .add_systems(
                Update,
                (
                    play_music.run_if(in_state(GameState::Playing)),
                    follow_the_music_volume.run_if(resource_changed::<PlayerSettings>),
                ),
            );
    }
}

/// Where the music is: a track playing, or quiet until a time.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct MusicPlayer {
    /// The track playing, if one is, and its entity while it has audio.
    pub playing: Option<Option<Entity>>,
    /// When the silence ends, in seconds of the game's time: none until
    /// the planet's music is known, when the first quiet starts.
    pub quiet_until: Option<f32>,
}

/// A track playing, with its sound's own volume, which the player's music
/// volume scales.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct MusicTrack {
    pub volume: f32,
}

/// Into a world: quiet, for a while worked out once its planet is known
/// (the client hears which it is after it's in the world).
fn start_quiet(mut player: ResMut<MusicPlayer>) {
    *player = MusicPlayer::default();
}

/// Where the local player is, for a track's `when`: its feet's height,
/// the sky light at its eyes (if their chunk is lit), and the time of day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listening {
    pub feet: f64,
    pub sky_light: Option<u8>,
    pub time: f64,
}

/// The tracks of `music` that may play for a player `listening` so, by
/// their index.
pub fn playable(music: &Music, listening: Listening) -> Vec<usize> {
    (music.tracks.iter().enumerate())
        .filter(|(_, track)| {
            (track.when).holds(listening.feet, listening.sky_light, listening.time)
        })
        .map(|(i, _)| i)
        .collect()
}

/// Ends a track that's done, and when a silence ends, plays one that may.
fn play_music(
    time: Res<Time>,
    content: Res<Content>,
    settings: Res<PlayerSettings>,
    clock: Res<crate::sky::SkyClock>,
    files: Res<SoundFiles>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    feet: Query<&Transform, With<LocalPlayer>>,
    eyes: Query<&GlobalTransform, With<FlyCamera>>,
    tracks: Query<(), With<MusicTrack>>,
    mut player: ResMut<MusicPlayer>,
    mut log: ResMut<SoundLog>,
    mut dice: Local<Dice>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    let Some(planet) = content.planet() else {
        return;
    };
    let Some(music) = &planet.music else {
        return;
    };
    let silence = |dice: &mut Dice| now + dice.between(music.silence.0, music.silence.1);
    let Some(quiet_until) = player.quiet_until else {
        let (least, most) = first_silence(music.silence);
        player.quiet_until = Some(now + dice.between(least, most));
        return;
    };
    match player.playing {
        // Still playing.
        Some(Some(entity)) if tracks.contains(entity) => return,
        // Over (or never had audio): quiet again.
        Some(_) => {
            *player = MusicPlayer {
                playing: None,
                quiet_until: Some(silence(&mut dice)),
            };
            return;
        }
        None if now < quiet_until => return,
        None => {}
    }
    let (Ok(feet), Ok(eyes)) = (feet.single(), eyes.single()) else {
        return;
    };
    let eyes = eyes.translation().floor().as_ivec3();
    let (coord, local) = ChunkCoord::split(eyes);
    let sky_light = (map.get(coord))
        .and_then(|chunk| lights.get(chunk).ok())
        .map(|light| light.at(local).get(SKY));
    let listening = Listening {
        feet: feet.translation.y as f64,
        sky_light,
        time: clock.time_of_day(&planet.sky),
    };
    let choices = playable(music, listening);
    if choices.is_empty() || settings.0.music <= 0.0 {
        player.quiet_until = Some(now + RETRY_SECONDS);
        return;
    }
    let track = &music.tracks[choices[dice.index(choices.len())]];
    let Some(sound) = content.sounds.get(track.sound as usize) else {
        return;
    };
    log.note(&sound.id);
    let audio = (!sound.files.is_empty())
        .then(|| files.playable(&sound.files[dice.index(sound.files.len())]))
        .flatten();
    let entity = audio.map(|audio| {
        commands
            .spawn((
                Name::new(format!("Music {}", sound.id)),
                AudioPlayer(audio),
                PlaybackSettings::DESPAWN
                    .with_volume(Volume::Linear(sound.volume * settings.0.music)),
                MusicTrack {
                    volume: sound.volume,
                },
                DespawnOnExit(GameState::Playing),
            ))
            .id()
    });
    player.playing = Some(entity);
}

/// How loud a track whose sound's volume is `volume` plays, all told:
/// times the music volume and the overall volume.
pub fn track_volume(volume: f32, settings: &defaria_core::settings::Settings) -> f32 {
    volume * settings.music * settings.volume
}

/// A track playing follows the volumes as they change. (Bevy applies the
/// overall volume to a sound only as it starts, so setting its sink's
/// volume afterwards takes it all.)
fn follow_the_music_volume(
    settings: Res<PlayerSettings>,
    mut tracks: Query<(&MusicTrack, &mut AudioSink)>,
) {
    for (track, mut sink) in &mut tracks {
        sink.set_volume(Volume::Linear(track_volume(track.volume, &settings.0)));
    }
}

#[cfg(test)]
mod tests;
