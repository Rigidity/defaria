//! Sound effects: what blocks sound like (`defaria_core::content::Sound`,
//! named by materials and blocks) when they're broken, placed, mined and
//! walked on, for every player's actions as well as the local one's,
//! played where they happen.
//!
//! Anything plays a sound by writing a [`PlaySound`]. This module writes
//! them for what the server shows of blocks (`defaria_core::effect`:
//! broken, placed and each blow of mining) and for footsteps: every
//! player drawn (the local one and other players' replicas) steps every
//! [`STRIDE`] blocks it walks on the ground, sounding like the block
//! under its feet.
//!
//! [`play_sounds`] picks one of the sound's variants at random and varies
//! its pitch a little, and plays it at its place, heard from the camera
//! ([`SpatialListener`]), at the player's volume (`settings`). Every
//! sound counts in the [`SoundLog`], whether or not it plays: a sound
//! with no files plays nothing, and neither does anything where there's
//! no audio (headless runs and tests leave Bevy's `AudioPlugin` out), so
//! the log is how they see what would have played (the headless `sounds`
//! command).

use bevy::{audio::Volume, platform::collections::HashMap, prelude::*};
use std::collections::BTreeMap;

use crate::{
    fly_camera::FlyCamera, net::FromServer, particles::Dice, replication::Replica,
    session::GameState, settings::PlayerSettings,
};
use defaria_core::{
    content::{BlockSound, BlockState, Content},
    effect::BlockEffectKind,
    net::ServerMessage,
    player::{LocalPlayer, Player},
    replication::Kind,
    world::{Chunk, ChunkCoord, ChunkMap},
};

/// How far a player walks between footsteps, in blocks.
pub const STRIDE: f32 = 1.8;
/// Farther than this in one frame is a jump to somewhere else, not a
/// walk: no footstep.
const TELEPORT: f32 = 4.0;
/// How far apart the listener's ears are, in blocks.
const EAR_GAP: f32 = 0.3;

pub struct SoundPlugin;

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Strides>()
            .add_message::<PlaySound>()
            .init_resource::<SoundLog>()
            .init_resource::<SoundHandles>()
            .add_observer(listen_from_the_camera)
            .add_observer(stride_the_local_player)
            .add_observer(stride_other_players)
            .add_systems(
                Update,
                (
                    (sounds_of_block_effects, footsteps),
                    play_sounds,
                    forget_handles.run_if(resource_changed::<Content>),
                    follow_the_volume.run_if(resource_changed::<PlayerSettings>),
                )
                    .chain(),
            );
    }
}

/// A sound to play this frame: one of [`Content::sounds`], by index, at a
/// place in the world.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct PlaySound {
    pub sound: u32,
    pub at: Vec3,
}

/// Every sound played (or that would have been, with nothing to play it
/// on), by its id: how many since the game started, and since
/// [`SoundLog::take`] was last called.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct SoundLog {
    total: BTreeMap<String, usize>,
    recent: BTreeMap<String, usize>,
}

impl SoundLog {
    fn note(&mut self, id: &str) {
        *self.total.entry(id.into()).or_default() += 1;
        *self.recent.entry(id.into()).or_default() += 1;
    }

    /// How many times the sound `id` has played.
    pub fn count(&self, id: &str) -> usize {
        self.total.get(id).copied().unwrap_or_default()
    }

    /// Every sound played and how many times, by id.
    pub fn total(&self) -> &BTreeMap<String, usize> {
        &self.total
    }

    /// The sounds played since this was last called, by id, and forgets
    /// them.
    pub fn take(&mut self) -> BTreeMap<String, usize> {
        std::mem::take(&mut self.recent)
    }

    /// The sounds played since this was last called, as the headless
    /// `sounds` command prints them: `fixture:stone 3, fixture:wood 1 (4,
    /// 9 since the start)`, or `none (9 since the start)`.
    pub fn report(&mut self) -> String {
        let recent = self.take();
        let all: usize = self.total.values().sum();
        if recent.is_empty() {
            return format!("none ({all} since the start)");
        }
        let count: usize = recent.values().sum();
        let each: Vec<String> = recent.iter().map(|(id, n)| format!("{id} {n}")).collect();
        format!("{} ({count}, {all} since the start)", each.join(", "))
    }
}

/// The audio of each sound file loaded so far, by asset path.
#[derive(Resource, Debug, Default)]
struct SoundHandles(HashMap<String, Handle<AudioSource>>);

/// How far a player has walked since its last footstep, and where its
/// feet were last frame.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct Strides {
    /// How far its feet are below its [`Transform`]: none for the local
    /// player, whose transform is at its feet; half its height for a
    /// replica, drawn about its middle.
    pub feet_below: f32,
    pub last: Option<Vec3>,
    pub walked: f32,
}

fn listen_from_the_camera(add: On<Add<FlyCamera>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert(SpatialListener::new(EAR_GAP));
}

fn stride_the_local_player(add: On<Add<LocalPlayer>>, mut commands: Commands) {
    commands.entity(add.entity).insert(Strides::default());
}

fn stride_other_players(add: On<Add<Replica>>, replicas: Query<&Replica>, mut commands: Commands) {
    if replicas
        .get(add.entity)
        .is_ok_and(|r| r.kind == Kind::Player)
    {
        commands.entity(add.entity).insert(Strides {
            feet_below: defaria_core::player::SIZE.y as f32 / 2.0,
            ..default()
        });
    }
}

/// The sound of what the server shows happening to a block.
fn sounds_of_block_effects(
    mut messages: MessageReader<FromServer>,
    content: Res<Content>,
    mut sounds: MessageWriter<PlaySound>,
) {
    for FromServer(message) in messages.read() {
        let ServerMessage::BlockEffect(effect) = message else {
            continue;
        };
        let event = match effect.kind {
            BlockEffectKind::Broken => BlockSound::Break,
            BlockEffectKind::Placed => BlockSound::Place,
            BlockEffectKind::Hit => BlockSound::Hit,
        };
        if let Some(sound) = block_sound(&content, effect.state, event) {
            sounds.write(PlaySound {
                sound,
                at: effect.pos.as_vec3() + Vec3::splat(0.5),
            });
        }
    }
}

/// The sound `state` makes for `event`, if any.
fn block_sound(content: &Content, state: BlockState, event: BlockSound) -> Option<u32> {
    content.states.get(state.0 as usize)?.sounds.get(event)
}

/// Each player drawn steps every [`STRIDE`] it walks on the ground: as
/// far across, whatever it climbs or falls. Flying, a player makes none.
fn footsteps(
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    mut walkers: Query<(&Transform, &mut Strides, Option<&Player>)>,
    mut sounds: MessageWriter<PlaySound>,
) {
    for (transform, mut strides, player) in &mut walkers {
        let feet = transform.translation - Vec3::Y * strides.feet_below;
        let last = strides.last.replace(feet);
        let Some(last) = last else {
            continue;
        };
        let moved = (feet - last).xz().length();
        if moved > TELEPORT {
            strides.walked = 0.0;
            continue;
        }
        let flying = player.is_some_and(|player| player.flying);
        // What it stands on: the block its feet are in or just above.
        let under = (feet - Vec3::Y * 0.05).floor().as_ivec3();
        let (coord, local) = ChunkCoord::split(under);
        let ground = map
            .get(coord)
            .and_then(|chunk| chunks.get(chunk).ok())
            .map(|chunk| chunk.at(local))
            .filter(|&block| !content.state(block).collision.is_empty());
        let Some(ground) = ground.filter(|_| !flying) else {
            // In the air, the next step comes a full stride after landing.
            strides.walked = 0.0;
            continue;
        };
        strides.walked += moved;
        if strides.walked >= STRIDE {
            strides.walked -= STRIDE;
            if let Some(sound) = block_sound(&content, ground, BlockSound::Step) {
                sounds.write(PlaySound { sound, at: feet });
            }
        }
    }
}

/// Plays each [`PlaySound`]: one of its variants at random, its pitch
/// varied, where it happens. Counted in the [`SoundLog`] whether or not
/// there's anything to play it on.
fn play_sounds(
    mut requests: MessageReader<PlaySound>,
    content: Res<Content>,
    mut log: ResMut<SoundLog>,
    mut handles: ResMut<SoundHandles>,
    assets: Option<Res<AssetServer>>,
    mut audio: Option<ResMut<Assets<AudioSource>>>,
    mut dice: Local<Dice>,
    mut commands: Commands,
) {
    for request in requests.read() {
        let Some(sound) = content.sounds.get(request.sound as usize) else {
            continue;
        };
        log.note(&sound.id);
        // Without Bevy's audio (headless, tests), nothing plays.
        let (Some(assets), Some(audio)) = (&assets, &mut audio) else {
            continue;
        };
        if sound.files.is_empty() {
            continue;
        }
        let path = &sound.files[dice.index(sound.files.len())];
        let handle = handles
            .0
            .entry(path.clone())
            .or_insert_with(|| match content.sound_bytes(path) {
                // A mod a server sent: its bytes are in memory.
                Some(bytes) => audio.add(AudioSource {
                    bytes: bytes.clone(),
                }),
                None => assets.load(path.clone()),
            })
            .clone();
        let pitch = 1.0 + dice.between(-sound.pitch, sound.pitch);
        commands.spawn((
            Name::new(format!("Sound {}", sound.id)),
            AudioPlayer(handle),
            PlaybackSettings::DESPAWN
                .with_spatial(true)
                .with_volume(Volume::Linear(sound.volume))
                .with_speed(pitch),
            Transform::from_translation(request.at),
            DespawnOnExit(GameState::Playing),
        ));
    }
}

/// Sounds load again from the new content's files.
fn forget_handles(mut handles: ResMut<SoundHandles>) {
    handles.0.clear();
}

/// Everything plays at the player's volume.
fn follow_the_volume(settings: Res<PlayerSettings>, volume: Option<ResMut<GlobalVolume>>) {
    if let Some(mut volume) = volume {
        volume.volume = Volume::Linear(settings.0.volume);
    }
}

#[cfg(test)]
mod tests;
