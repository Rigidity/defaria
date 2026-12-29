//! Music: now and then a track from the planet's `music`
//! (`defaria_core::content::Music`), with silence between.
//!
//! Playing a world, the first track comes after a shorter quiet (a sixth
//! to a half of the planet's shortest silence, [`first_silence`]); after
//! each, a silence of the planet's `silence` (picked at random in its
//! range). When the silence ends, pick at random from tracks matching
//! the current biome and the local player's surroundings ([`AroundPlayer`]).
//! With no match, stay quiet and try again after [`RETRY_SECONDS`].
//! A track plays to its end wherever the player goes.
//!
//! A track plays as it is (not from a place, and at its own pitch: its
//! sound's `pitch` isn't used), at its sound's volume times the player's
//! music volume (`settings`) and the overall volume. The
//! music volume at 0 plays nothing. Every track counts in the
//! [`SoundLog`] by its sound's id as it starts, whether or not there's
//! audio to play it on: headless runs and tests have none, so there a
//! track ends as it starts.

use bevy::{audio::Volume, prelude::*, transform::TransformSystems};

use crate::{
    arrival::Region,
    fly_camera::FlyCamera,
    particles::Dice,
    session::GameState,
    settings::PlayerSettings,
    sound::{SoundFiles, SoundLog},
    surroundings::AroundPlayer,
};
use defaria_core::{
    content::{Content, Music, hazard::Surroundings},
    player::LocalPlayer,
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
                // Arrival applies the server's biome to the player in Update.
                PostUpdate,
                (
                    // Queue the track before Bevy starts audio after propagation.
                    // Its sink must be ready for volume changes next frame.
                    play_music
                        .before(TransformSystems::Propagate)
                        .run_if(in_state(GameState::Playing)),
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

/// The tracks of `music` that may play for a player with this `around`
/// them, by their index.
pub fn playable(music: &Music, around: &Surroundings, biome: Option<&str>) -> Vec<usize> {
    (music.tracks.iter().enumerate())
        .filter(|(_, track)| {
            track.when.holds(around)
                && (track.biomes.is_empty()
                    || track.biomes.iter().any(|id| Some(id.as_str()) == biome))
        })
        .map(|(i, _)| i)
        .collect()
}

/// Ends a track that's done, and when a silence ends, plays one that may.
fn play_music(
    origin: crate::origin::Origin,
    time: Res<Time>,
    content: Res<Content>,
    settings: Res<PlayerSettings>,
    files: Res<SoundFiles>,
    around: AroundPlayer,
    regions: Query<&Region, With<LocalPlayer>>,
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
    let Some(around) =
        (eyes.single().ok()).and_then(|eyes| around.read(origin.previous(eyes), planet))
    else {
        return;
    };
    let biome = regions
        .single()
        .ok()
        .filter(|region| region.planet == planet.id)
        .map(|region| region.id.as_str());
    let choices = playable(music, &around, biome);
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
