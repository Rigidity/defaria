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
//! under its feet. And those the server says were heard somewhere
//! (`defaria_core::effect::SoundAt`): the engine's own events (an item
//! picked up or thrown, eating, a tool breaking) and what mods' scripts
//! play. A button clicked, another of the engine's events, plays where the
//! player is, not from a place. An event plays the sound whose `plays`
//! names it, if any.
//!
//! Every sound file loads as the content does, and plays only once it's
//! been checked to decode ([`decodes`]): Bevy's decoder panics on a file
//! that doesn't, and a server's mods could send one.
//!
//! [`play_sounds`] picks one of the sound's variants at random and varies
//! its pitch a little, and plays it at its place, heard from the camera
//! ([`SpatialListener`]), fading with distance ([`SPATIAL_SCALE`]), at the
//! player's volume (`settings`). Every
//! sound counts in the [`SoundLog`], whether or not it plays: a sound
//! with no files plays nothing, and neither does anything where there's
//! no audio (headless runs and tests leave Bevy's `AudioPlugin` out), so
//! the log is how they see what would have played (the headless `sounds`
//! command).

use bevy::{
    audio::{SpatialScale, Volume},
    picking::{events::PointerClick, pointer::PointerButton},
    platform::collections::HashMap,
    prelude::*,
    ui::InteractionDisabled,
};
use std::collections::BTreeMap;

use crate::{
    fly_camera::FlyCamera,
    net::FromServer,
    particles::Dice,
    replication::Replica,
    session::GameState,
    settings::PlayerSettings,
    ui::{UiButton, toggle::UiToggle},
};
use defaria_core::{
    content::{BlockSound, BlockState, Content, GameSound},
    effect::BlockEffectKind,
    net::ServerMessage,
    player::{LocalPlayer, Player},
    replication::Kind,
    world::{Chunk, ChunkCoord, ChunkMap, VoxelBlock},
};

/// How far a player walks between footsteps, in blocks.
pub const STRIDE: f32 = 1.8;
/// The least time between the sounds of hits on one block, in seconds: a
/// drill's come quicker than they can be told apart.
pub const HIT_GAP: f32 = 0.12;
/// Farther than this in one frame is a jump to somewhere else, not a
/// walk: no footstep.
const TELEPORT: f32 = 4.0;
/// How far apart the listener's ears are, in blocks.
const EAR_GAP: f32 = 0.3;
/// Blocks a unit of distance is to the audio: sounds fade with the
/// square of the distance past one unit, so they play at full volume
/// within 4 blocks, a sixteenth at 16 and a sixty-fourth at 32.
pub const SPATIAL_SCALE: f32 = 0.25;
/// Farther from the listener than this, in blocks, a sound isn't played
/// (it'd be too quiet to hear), though it's still counted.
pub const HEARD_WITHIN: f32 = 48.0;

pub struct SoundPlugin;

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Strides>()
            .add_message::<PlaySound>()
            .init_resource::<SoundLog>()
            .init_resource::<SoundFiles>()
            .init_resource::<DecodeCheck>()
            .add_observer(listen_from_the_camera)
            .add_observer(stride_the_local_player)
            .add_observer(stride_other_players)
            .add_observer(hear_buttons)
            .add_systems(
                Update,
                (
                    (sounds_of_block_effects, sounds_from_the_server, footsteps),
                    // Only with Bevy's audio (not headless, nor in tests).
                    (
                        load_sound_files.run_if(resource_changed::<Content>),
                        check_sound_files,
                    )
                        .chain()
                        .run_if(resource_exists::<Assets<AudioSource>>),
                    play_sounds,
                    follow_the_volume.run_if(resource_changed::<PlayerSettings>),
                )
                    .chain(),
            );
    }
}

/// A sound to play this frame: one of [`Content::sounds`], by index, at a
/// place in the world, or with no place (a button's click), heard as it
/// is.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct PlaySound {
    pub sound: u32,
    pub at: Option<bevy::math::DVec3>,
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
    /// Counts the sound `id` as played.
    pub fn note(&mut self, id: &str) {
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

/// Every sound file's audio, by asset path, loaded as the content comes,
/// and whether it's been checked to decode: Bevy's decoder panics on a
/// file that doesn't (not Ogg Vorbis, or cut short), so only those that
/// do are played.
#[derive(Resource, Debug, Default)]
pub struct SoundFiles(HashMap<String, SoundFile>);

impl SoundFiles {
    /// The audio of the file at asset path `path`, if it's loaded and
    /// decodes.
    pub fn playable(&self, path: &str) -> Option<Handle<AudioSource>> {
        (self.0.get(path))
            .filter(|file| file.decodes == Some(true))
            .map(|file| file.handle.clone())
    }
}

#[derive(Debug)]
struct SoundFile {
    handle: Handle<AudioSource>,
    /// Whether it decodes: `None` until it's loaded and checked.
    decodes: Option<bool>,
}

/// Whether audio bytes decode, as Bevy's audio will decode them to play
/// them. A resource, so tests (which have no real audio to play) can say.
#[derive(Resource, Clone, Copy)]
pub struct DecodeCheck(pub fn(&[u8]) -> bool);

impl Default for DecodeCheck {
    fn default() -> Self {
        Self(decodes)
    }
}

/// Whether `bytes` are audio that Bevy can play: the decoder it builds
/// for them builds.
pub fn decodes(bytes: &[u8]) -> bool {
    let bytes: std::sync::Arc<[u8]> = bytes.into();
    rodio::Decoder::builder()
        .with_byte_len(bytes.len() as u64)
        .with_data(std::io::Cursor::new(bytes))
        .build()
        .is_ok()
}

/// How far a player has walked since its last footstep, and where its
/// feet were last frame: the local player's at its [`Transform`], a
/// replica's where its [`DrawnPose`](crate::replication::DrawnPose)
/// says.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct Strides {
    pub last: Option<bevy::math::DVec3>,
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
        commands.entity(add.entity).insert(Strides::default());
    }
}

/// The sound of what the server shows happening to a block: each hit's no
/// closer to the last on it than [`HIT_GAP`].
fn sounds_of_block_effects(
    mut messages: MessageReader<FromServer>,
    content: Res<Content>,
    time: Res<Time>,
    mut hits: Local<HashMap<IVec3, f32>>,
    mut sounds: MessageWriter<PlaySound>,
) {
    for FromServer(message) in messages.read() {
        let ServerMessage::BlockEffect(effect) = message else {
            continue;
        };
        if let BlockEffectKind::Hit | BlockEffectKind::Blocked = effect.kind {
            let now = time.elapsed_secs();
            hits.retain(|_, last| (0.0..HIT_GAP).contains(&(now - *last)));
            if hits.contains_key(&effect.pos) {
                continue;
            }
            hits.insert(effect.pos, now);
        }
        let event = match effect.kind {
            BlockEffectKind::Broken => BlockSound::Break,
            BlockEffectKind::Placed => BlockSound::Place,
            BlockEffectKind::Hit => BlockSound::Hit,
            BlockEffectKind::Blocked => BlockSound::Hit,
        };
        // What can't be damaged sounds the same whatever it is, if a sound
        // `plays` for it.
        let blocked = (effect.kind == BlockEffectKind::Blocked)
            .then(|| content.game_sound(GameSound::Blocked))
            .flatten();
        if let Some(sound) = blocked.or_else(|| block_sound(&content, effect.state, event)) {
            sounds.write(PlaySound {
                sound,
                at: Some(effect.pos.as_dvec3() + 0.5),
            });
        }
    }
}

/// The sounds the server says were heard somewhere (an item picked up,
/// a script's).
fn sounds_from_the_server(
    mut messages: MessageReader<FromServer>,
    mut sounds: MessageWriter<PlaySound>,
) {
    for FromServer(message) in messages.read() {
        if let ServerMessage::Sound(heard) = message {
            sounds.write(PlaySound {
                sound: heard.sound,
                at: Some(heard.at),
            });
        }
    }
}

/// Every button and toggle clicks ([`click`]) when it's clicked.
fn hear_buttons(add: On<Add<(UiButton, UiToggle)>>, mut commands: Commands) {
    commands.entity(add.entity).observe(click);
}

/// A button clicked with the left button clicks, wherever it is: on a
/// screen, the pause menu or the main menu; a disabled one doesn't.
fn click(
    click: On<PointerClick>,
    disabled: Query<(), With<InteractionDisabled>>,
    content: Option<Res<Content>>,
    mut sounds: MessageWriter<PlaySound>,
) {
    if click.button != PointerButton::Primary || disabled.contains(click.entity) {
        return;
    }
    if let Some(sound) = content.and_then(|content| content.game_sound(GameSound::Click)) {
        sounds.write(PlaySound { sound, at: None });
    }
}

/// The sound `state` makes for `event`, if any.
fn block_sound(content: &Content, state: BlockState, event: BlockSound) -> Option<u32> {
    content.states.get(state.0 as usize)?.sounds.get(event)
}

/// Each player drawn steps every [`STRIDE`] it goes across, sounding
/// like what it stands on: the distance counts in the air too (a jump, a
/// step down a stair), and the step falls when it's next on the ground,
/// so running downhill or hopping along still steps, landing included.
/// Flying, swimming flat, or a jump to somewhere else, starts the stride
/// again.
fn footsteps(
    origin: crate::origin::Origin,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    mut walkers: Query<(
        &Transform,
        &mut Strides,
        Option<&Player>,
        Option<&crate::replication::DrawnPose>,
    )>,
    mut sounds: MessageWriter<PlaySound>,
) {
    let block = |at: IVec3| {
        let (coord, local) = ChunkCoord::split(at);
        let chunk = chunks.get(map.get(coord)?).ok()?;
        Some(chunk.block_at(local))
    };
    for (transform, mut strides, player, drawn) in &mut walkers {
        // A replica's feet are where its pose says, whatever its figure's
        // shape.
        let feet = drawn.map_or_else(|| origin.world(transform.translation), |drawn| drawn.0.feet);
        let last = strides.last.replace(feet);
        let Some(last) = last else {
            continue;
        };
        let moved = (feet - last).xz().length() as f32;
        // Flying or swimming flat isn't walking (nor is crawling in the
        // swim pose on land, through a low gap: silent for now).
        let swimming = player.is_some_and(|player| player.swimming)
            || drawn.is_some_and(|drawn| drawn.0.swimming);
        if moved > TELEPORT || player.is_some_and(|player| player.flying) || swimming {
            strides.walked = 0.0;
            continue;
        }
        strides.walked += moved;
        if strides.walked < STRIDE {
            continue;
        }
        let Some(ground) = ground_under(&content, feet, block) else {
            continue;
        };
        // A long way through the air steps once, as it lands.
        strides.walked = (strides.walked - STRIDE) % STRIDE;
        if let Some(sound) = ground {
            sounds.write(PlaySound {
                sound,
                at: Some(feet),
            });
        }
    }
}

/// What a player with its feet at `feet` stands on, if it stands on
/// anything: the step sound (if any) of the block under the middle of its
/// feet, or else under a corner of them, the first that has something to
/// stand on (`block` reads the voxels). A body hanging over an edge, or
/// half way up a step, still stands.
pub fn ground_under(
    content: &Content,
    feet: impl Into<bevy::math::DVec3>,
    block: impl Fn(IVec3) -> Option<VoxelBlock>,
) -> Option<Option<u32>> {
    let feet = feet.into();
    let half = defaria_core::player::SIZE.x / 2.0;
    let probes = [
        bevy::math::DVec2::ZERO,
        bevy::math::DVec2::new(-half, -half),
        bevy::math::DVec2::new(half, -half),
        bevy::math::DVec2::new(-half, half),
        bevy::math::DVec2::new(half, half),
    ];
    probes.into_iter().find_map(|offset| {
        let at = (feet + bevy::math::DVec3::new(offset.x, -0.05, offset.y))
            .floor()
            .as_ivec3();
        let parts = match block(at)? {
            VoxelBlock::One(state) => vec![state],
            // The upper (or either) half first.
            VoxelBlock::Halves([low, high]) => vec![high, low],
        };
        let solid: Vec<BlockState> = parts
            .into_iter()
            .filter(|&state| !content.state(state).collision.is_empty())
            .collect();
        (!solid.is_empty()).then(|| {
            solid
                .iter()
                .find_map(|&state| block_sound(content, state, BlockSound::Step))
        })
    })
}

/// Loads every sound file of the content, from memory (a mod a server
/// sent) or the asset server, to be checked before it plays.
fn load_sound_files(
    content: Res<Content>,
    mut files: ResMut<SoundFiles>,
    assets: Res<AssetServer>,
    mut audio: ResMut<Assets<AudioSource>>,
) {
    // What's on disk and already loaded is kept as it is: loading it
    // again gives the same asset, with no event to check it by.
    let mut old = std::mem::take(&mut files.0);
    for path in content.sounds.iter().flat_map(|sound| &sound.files) {
        if files.0.contains_key(path) {
            continue;
        }
        if content.sound_bytes(path).is_none()
            && let Some(kept) = old.remove(path)
        {
            files.0.insert(path.clone(), kept);
            continue;
        }
        let handle = match content.sound_bytes(path) {
            Some(bytes) => audio.add(AudioSource {
                bytes: bytes.clone(),
            }),
            None => assets.load(path.clone()),
        };
        files.0.insert(
            path.clone(),
            SoundFile {
                handle,
                decodes: None,
            },
        );
    }
}

/// Checks each sound file as it loads (or loads again, edited), and says
/// which won't play.
fn check_sound_files(
    mut events: MessageReader<AssetEvent<AudioSource>>,
    audio: Res<Assets<AudioSource>>,
    check: Res<DecodeCheck>,
    mut files: ResMut<SoundFiles>,
) {
    for event in events.read() {
        let (AssetEvent::Added { id }
        | AssetEvent::Modified { id }
        | AssetEvent::LoadedWithDependencies { id }) = *event
        else {
            continue;
        };
        let Some(source) = audio.get(id) else {
            continue;
        };
        let decodes = (check.0)(&source.bytes);
        for (path, file) in &mut files.0 {
            if file.handle.id() == id {
                if !decodes && file.decodes != Some(false) {
                    warn!("{path} isn't audio the game can play (Ogg Vorbis); it plays nothing");
                }
                file.decodes = Some(decodes);
            }
        }
    }
}

/// Plays each [`PlaySound`]: one of its variants at random, its pitch
/// varied, where it happens, if that file has loaded and decodes.
/// Counted in the [`SoundLog`] whether or not there's anything to play it
/// on. One sooner after the last than its `gap` is left out, and isn't
/// counted, unless the last was much further off ([`drowns`]).
fn play_sounds(
    origin: crate::origin::Origin,
    mut requests: MessageReader<PlaySound>,
    content: Res<Content>,
    mut log: ResMut<SoundLog>,
    files: Res<SoundFiles>,
    listeners: Query<&GlobalTransform, With<SpatialListener>>,
    // Real time: buttons click while the game's is paused.
    time: Res<Time<Real>>,
    // When each sound with a `gap` last played, and how far off.
    mut last: Local<HashMap<u32, (f64, f32)>>,
    mut dice: Local<Dice>,
    mut commands: Commands,
) {
    if content.is_changed() {
        // Other content numbers its sounds its own way.
        last.clear();
    }
    let now = time.elapsed_secs_f64();
    for request in requests.read() {
        let Some(sound) = content.sounds.get(request.sound as usize) else {
            continue;
        };
        // One that's nowhere, such as a click, is as near as can be.
        let distance = request.at.map_or(0.0, |at| {
            (listeners.iter())
                .map(|ear| origin.previous(ear).distance(at) as f32)
                .fold(f32::INFINITY, f32::min)
        });
        let far = distance > HEARD_WITHIN;
        if sound.gap > 0.0 && !far {
            if let Some(&(then, last)) = last.get(&request.sound)
                && now - then < sound.gap as f64
                && drowns(last, distance)
            {
                continue;
            }
            last.insert(request.sound, (now, distance));
        }
        log.note(&sound.id);
        if sound.files.is_empty() || far {
            continue;
        }
        let path = &sound.files[dice.index(sound.files.len())];
        // Not there without Bevy's audio (headless, tests), and not played
        // until it's loaded and decodes.
        let Some(audio) = files.playable(path) else {
            continue;
        };
        let pitch = 1.0 + dice.between(-sound.pitch, sound.pitch);
        let settings = PlaybackSettings::DESPAWN
            .with_volume(Volume::Linear(sound.volume))
            .with_speed(pitch);
        let mut playing =
            commands.spawn((Name::new(format!("Sound {}", sound.id)), AudioPlayer(audio)));
        match request.at {
            Some(at) => playing.insert((
                settings
                    .with_spatial(true)
                    .with_spatial_scale(SpatialScale::new(SPATIAL_SCALE)),
                crate::origin::Anchor(at),
                Transform::from_translation(origin.local(at)),
                DespawnOnExit(GameState::Playing),
            )),
            // A click, which may be on the menu.
            None => playing.insert(settings),
        };
    }
}

/// Whether a sound that's just played `last` blocks off leaves no need for
/// the same one `distance` off: unless that's less than half as far, so
/// what another player picks up in the distance doesn't keep the player's
/// own quiet. Within [`BESIDE`], everything's as near.
fn drowns(last: f32, distance: f32) -> bool {
    distance.max(BESIDE) * 2.0 > last
}

/// Sounds nearer than this, in blocks, are as good as at the ear.
const BESIDE: f32 = 4.0;

/// Everything plays at the player's volume.
fn follow_the_volume(settings: Res<PlayerSettings>, volume: Option<ResMut<GlobalVolume>>) {
    if let Some(mut volume) = volume {
        volume.volume = Volume::Linear(settings.0.volume);
    }
}

#[cfg(test)]
mod tests;
