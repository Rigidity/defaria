//! Looped sounds that go on while something lasts, rather than once for
//! an event (`sound`): machines working, fluid flowing, rain, and a
//! planet's background ambience.
//!
//! - **In the world**, heard from where they are and fading with
//!   distance as other sounds do: a machine in its active state whose
//!   `machine.sound` is set (`Content::running_sound`), and fluid
//!   flowing, each fluid's `sound` from the middle of where it flows in
//!   a chunk, louder the more of it flows there ([`FULL_FLOW`] voxels is
//!   full volume). Each chunk's are found when it changes
//!   ([`ChunkSounds`]). Only the nearest [`MAX_LOOPS`] within
//!   [`LOOP_RANGE`] play.
//! - **Rain**: the planet's `weather.sound`, as loud as it rains
//!   (`weather::Clouds`), quieter under cover ([`shelter`]).
//! - **Ambience**: each of the planet's `ambience` while its `when` holds
//!   for the local player (as a music track's does).
//!
//! Every loop fades in and out over [`FADE_SECONDS`] as it starts and
//! stops, so nothing cuts in or out. The loops wanted are worked out every
//! [`CHOOSE_SECONDS`] into [`Loops`], which keeps what each is and how
//! loud it is now. Each counts in the [`SoundLog`] as it starts, whether
//! or not there's audio to play it on: headless runs and tests have none,
//! but keep [`Loops`] all the same, so they can see what's playing.

use bevy::{
    audio::{SpatialScale, Volume},
    platform::collections::HashMap,
    prelude::*,
};

use crate::{
    meshing::DRAWN_FLOW,
    session::GameState,
    settings::PlayerSettings,
    sound::{SPATIAL_SCALE, SoundFiles, SoundLog},
    surroundings::AroundPlayer,
    weather::Clouds,
};
use defaria_core::{
    content::{BlockState, Content, FULL_FLUID},
    world::{Chunk, ChunkCoord, ChunkMap, VoxelFluid},
};

/// The most loops in the world (machines and flowing fluid) playing at
/// once: the nearest.
pub const MAX_LOOPS: usize = 8;
/// How far from the listener, in blocks, a loop in the world plays.
pub const LOOP_RANGE: f32 = 24.0;
/// How long a loop takes to fade in or out, in seconds.
pub const FADE_SECONDS: f32 = 1.0;
/// How often the loops wanted are worked out again, in seconds.
pub const CHOOSE_SECONDS: f32 = 0.25;
/// How many voxels of a fluid flowing in a chunk sound it at full volume;
/// fewer, quieter.
pub const FULL_FLOW: f32 = 12.0;
/// How far up from the eyes, in blocks, open sky makes the player only
/// sheltered from the rain, not out of hearing of it.
pub const ROOF_REACH: i32 = 12;
/// How loud rain is under a roof with open sky above it, at least, as a
/// share of in the open.
pub const SHELTERED: f32 = 0.3;

pub struct AmbiencePlugin;

impl Plugin for AmbiencePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ChunkSounds>()
            .init_resource::<Loops>()
            .add_systems(OnEnter(GameState::Playing), forget_loops)
            .add_systems(
                Update,
                (
                    forget_loops.run_if(resource_changed::<Content>),
                    find_chunk_sounds,
                    choose_loops,
                    fade_loops,
                )
                    .chain()
                    .run_if(in_state(GameState::Playing)),
            );
    }
}

/// What a loop is: what makes it, and so where it's heard from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoopKey {
    /// A machine working at this voxel.
    Machine(IVec3),
    /// A fluid's sound, flowing in this chunk.
    Flow { chunk: IVec3, sound: u32 },
    /// The rain.
    Rain,
    /// The variant loop, keyed separately so a previous sound can fade.
    Precipitation(u32),
    /// One of the planet's `ambience`, by its index.
    Ambience(usize),
}

/// A loop playing, or fading out.
#[derive(Debug, Clone, PartialEq)]
pub struct Loop {
    /// Its sound, by its index in [`Content::sounds`].
    pub sound: u32,
    /// Where it's heard from; `None`, as it is.
    pub at: Option<bevy::math::DVec3>,
    /// How loud it should be, 0 to 1 of its sound's volume: 0 when it's
    /// stopping.
    pub target: f32,
    /// How loud it is now, fading toward `target`.
    pub level: f32,
    /// Its audio, while there's any.
    pub entity: Option<Entity>,
}

/// Every loop playing, by what makes it.
#[derive(Resource, Debug, Default)]
pub struct Loops(pub HashMap<LoopKey, Loop>);

impl Loops {
    /// The loops playing (not fading out), and what makes each.
    pub fn sounding(&self) -> impl Iterator<Item = (&LoopKey, &Loop)> {
        self.0.iter().filter(|(_, playing)| playing.target > 0.0)
    }
}

/// The looped sounds in a chunk, found when it changes: each machine
/// working, and each fluid flowing.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct ChunkSounds {
    /// Each machine working: where it is, and its sound.
    pub machines: Vec<(IVec3, u32)>,
    /// Each fluid sound flowing: the sound, how many voxels flow, and the
    /// middle of them.
    pub flowing: Vec<(u32, usize, bevy::math::DVec3)>,
}

/// Into a world, or other content: nothing's playing.
fn forget_loops(mut loops: ResMut<Loops>, mut commands: Commands) {
    for (_, playing) in loops.0.drain() {
        if let Some(entity) = playing.entity {
            commands.entity(entity).try_despawn();
        }
    }
}

/// Finds the looped sounds of each chunk within hearing ([`near`]) as it
/// comes within it or changes (or all, with other content). When the
/// listener moves to another chunk, those left out of hearing forget
/// theirs, to find them again if they come back within it.
fn find_chunk_sounds(
    origin: crate::origin::Origin,
    content: Res<Content>,
    map: Res<ChunkMap>,
    all: Query<&Chunk>,
    ears: Query<&GlobalTransform, With<SpatialListener>>,
    chunks: Query<(Ref<Chunk>, Option<&ChunkSounds>)>,
    found: Query<(Entity, &ChunkCoord), With<ChunkSounds>>,
    mut last: Local<Option<ChunkCoord>>,
    mut commands: Commands,
) {
    let Ok(ear) = ears.single() else {
        return;
    };
    let (centre, _) = ChunkCoord::split(origin.previous(ear).floor().as_ivec3());
    if last.replace(centre) != Some(centre) {
        for (entity, coord) in &found {
            if !near(centre, *coord) {
                commands.entity(entity).remove::<ChunkSounds>();
            }
        }
    }
    let fluid_at = |pos: IVec3| -> Option<(BlockState, Option<VoxelFluid>)> {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = all.get(map.get(coord)?).ok()?;
        Some((chunk.at(local), chunk.fluid_at(local)))
    };
    for coord in centre.around(REACH) {
        let Some(entity) = map.get(coord) else {
            continue;
        };
        let Ok((chunk, had)) = chunks.get(entity) else {
            continue;
        };
        if had.is_some() && !chunk.is_changed() && !content.is_changed() {
            continue;
        }
        let sounds = chunk_sounds(&content, coord, &chunk, fluid_at);
        if had != Some(&sounds) {
            commands.entity(entity).insert(sounds);
        }
    }
}

/// How many chunks each way from the listener's loops may be heard from,
/// within [`LOOP_RANGE`].
const REACH: i32 = LOOP_RANGE as i32 / defaria_core::world::CHUNK_SIZE as i32 + 1;

/// Whether the chunk at `coord` may hold loops heard from the chunk at
/// `centre`, within [`LOOP_RANGE`].
pub fn near(centre: ChunkCoord, coord: ChunkCoord) -> bool {
    (coord.0 - centre.0).abs().max_element() <= REACH
}

/// The looped sounds in the chunk at `coord`: its machines working, and
/// its fluid flowing ([`flowing`]). `around` reads a voxel's block and
/// fluid by world position, in this chunk or another.
pub fn chunk_sounds(
    content: &Content,
    coord: ChunkCoord,
    chunk: &Chunk,
    around: impl Fn(IVec3) -> Option<(BlockState, Option<VoxelFluid>)>,
) -> ChunkSounds {
    let origin = coord.origin();
    let mut sounds = ChunkSounds::default();
    if chunk.voxels().uniform().is_none() {
        for (index, &state) in chunk.voxels().iter().enumerate() {
            if let Some(sound) = content.running_sound(state) {
                sounds
                    .machines
                    .push((origin + Chunk::position_of(index), sound));
            }
        }
    }
    // A chunk of one fluid throughout (a sea's) is still.
    if chunk.fluid_layer().uniform().is_some() {
        return sounds;
    }
    let mut found: Vec<(u32, usize, bevy::math::DVec3)> = Vec::new();
    for (index, fluid) in chunk.fluids() {
        let Some(sound) = (content.state(fluid.kind).fluid.as_ref()).and_then(|f| f.sound) else {
            continue;
        };
        let pos = origin + Chunk::position_of(index);
        if !flowing(content, pos, fluid, &around) {
            continue;
        }
        let middle = pos.as_dvec3() + 0.5;
        match found.iter_mut().find(|(s, ..)| *s == sound) {
            Some((_, count, sum)) => {
                *count += 1;
                *sum += middle;
            }
            None => found.push((sound, 1, middle)),
        }
    }
    sounds.flowing = (found.into_iter())
        .map(|(sound, count, sum)| (sound, count, sum / count as f64))
        .collect();
    sounds
}

/// Whether `fluid` at `pos` is flowing, as flow goes by: falling into the
/// voxel below while it has room for it, or (at least a `film` deep)
/// running across into a neighbour with room that's dry, or holds the same
/// fluid lower by at least a `ripple` (and [`DRAWN_FLOW`], as the mesher
/// draws a surface flowing; it doesn't count spreading onto dry ground,
/// whose faces it draws falling at the front). `around` reads a voxel's block and
/// fluid; one it can't read (not loaded) counts as still.
pub fn flowing(
    content: &Content,
    pos: IVec3,
    fluid: VoxelFluid,
    around: impl Fn(IVec3) -> Option<(BlockState, Option<VoxelFluid>)>,
) -> bool {
    let Some(definition) = content.state(fluid.kind).fluid.as_ref() else {
        return false;
    };
    let level = |block: BlockState, there: Option<VoxelFluid>| {
        there.map_or(0, |there| there.amount)
            + FULL_FLUID.saturating_sub(content.state(block).fluid_room)
    };
    if let Some((block, below)) = around(pos - IVec3::Y) {
        let room = content.state(block).fluid_room;
        let falls = match below {
            None => room > 0,
            Some(below) => below.kind == fluid.kind && below.amount < room,
        };
        if falls {
            return true;
        }
    }
    if fluid.amount < definition.film.max(1) {
        return false;
    }
    let Some((here_block, _)) = around(pos) else {
        return false;
    };
    let here = level(here_block, Some(fluid));
    [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
        .into_iter()
        .filter_map(|side| around(pos + side))
        .any(|(block, there)| {
            if content.state(block).fluid_room == 0 {
                return false;
            }
            match there {
                None => true,
                Some(there) if there.kind == fluid.kind => {
                    here >= level(block, Some(there)) + definition.ripple.max(DRAWN_FLOW)
                }
                Some(_) => false,
            }
        })
}

/// How much of the rain is heard with `sky_light` (0 to 15) at the eyes:
/// all of it in the open, less the less sky they see, but at least
/// [`SHELTERED`] when open sky is near above them (`sky_above`), under a
/// roof; underground, none.
pub fn shelter(sky_light: u8, sky_above: bool) -> f32 {
    let open = sky_light as f32 / SKY_MAX;
    if sky_above { open.max(SHELTERED) } else { open }
}

const SKY_MAX: f32 = 15.0;

/// A loop wanted now: what makes it, its sound, where, and how loud.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wanted {
    pub key: LoopKey,
    pub sound: u32,
    pub at: Option<bevy::math::DVec3>,
    pub volume: f32,
}

/// The loops in the world to play, heard from `ear`: those within
/// [`LOOP_RANGE`], nearest first, at most [`MAX_LOOPS`].
pub fn nearest<'a>(
    ear: bevy::math::DVec3,
    chunks: impl Iterator<Item = (IVec3, &'a ChunkSounds)>,
) -> Vec<Wanted> {
    let mut wanted: Vec<(f32, Wanted)> = Vec::new();
    for (origin, sounds) in chunks {
        for &(pos, sound) in &sounds.machines {
            let at = pos.as_dvec3() + 0.5;
            wanted.push((
                at.distance(ear) as f32,
                Wanted {
                    key: LoopKey::Machine(pos),
                    sound,
                    at: Some(at),
                    volume: 1.0,
                },
            ));
        }
        for &(sound, count, at) in &sounds.flowing {
            wanted.push((
                at.distance(ear) as f32,
                Wanted {
                    key: LoopKey::Flow {
                        chunk: origin,
                        sound,
                    },
                    sound,
                    at: Some(at),
                    volume: (count as f32 / FULL_FLOW).min(1.0),
                },
            ));
        }
    }
    wanted.retain(|(distance, _)| *distance <= LOOP_RANGE);
    wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
    wanted.truncate(MAX_LOOPS);
    wanted.into_iter().map(|(_, wanted)| wanted).collect()
}

/// Works out the loops wanted now, every [`CHOOSE_SECONDS`], and starts
/// those that aren't playing and stops those no longer wanted (each
/// fading).
fn choose_loops(
    origin: crate::origin::Origin,
    time: Res<Time>,
    content: Res<Content>,
    clouds: Option<Res<Clouds>>,
    around: AroundPlayer,
    chunks: Query<(&ChunkCoord, &ChunkSounds)>,
    ears: Query<&GlobalTransform, With<SpatialListener>>,
    mut loops: ResMut<Loops>,
    mut log: ResMut<SoundLog>,
    mut since: Local<Option<f32>>,
) {
    let now = time.elapsed_secs();
    if since.is_some_and(|last| now - last < CHOOSE_SECONDS) {
        return;
    }
    let Ok(ear) = ears.single() else {
        return;
    };
    *since = Some(now);
    let ear = origin.previous(ear);
    let (centre, _) = ChunkCoord::split(ear.floor().as_ivec3());
    let heard = (chunks.iter())
        .filter(|(coord, _)| near(centre, **coord))
        .map(|(coord, sounds)| (coord.origin(), sounds));
    let mut wanted = nearest(ear, heard);

    if let Some(planet) = content.planet() {
        if let (Some(weather), Some(clouds)) = (&planet.weather, clouds)
            && clouds.rain > 0.0
        {
            let variant = weather.variant(clouds.shown.as_deref());
            let eyes = ear.floor().as_ivec3();
            let sky_light = around.sky_light(eyes).filter(|_| !around.under_roof(eyes));
            let sky_above =
                (1..=ROOF_REACH).any(|up| around.sky_light(eyes + IVec3::Y * up) == Some(15));
            let level = clouds.rain * shelter(sky_light.unwrap_or(0), sky_above);
            if let Some(sound) = variant.and_then(|v| v.sound)
                && level > 0.0
            {
                wanted.push(Wanted {
                    key: LoopKey::Precipitation(sound),
                    sound,
                    at: None,
                    volume: level,
                });
            }
            let volume = level * variant.map_or(1.0, |v| v.rain_volume);
            if let Some(sound) = weather.sound
                && volume > 0.0
            {
                wanted.push(Wanted {
                    key: LoopKey::Rain,
                    sound,
                    at: None,
                    volume,
                });
            }
        }
        let around = around.read(ear, planet);
        for (i, ambience) in planet.ambience.iter().enumerate() {
            if around.is_some_and(|around| ambience.when.holds(&around)) {
                wanted.push(Wanted {
                    key: LoopKey::Ambience(i),
                    sound: ambience.sound,
                    at: None,
                    volume: 1.0,
                });
            }
        }
    }
    want(&mut loops, &wanted, &content, &mut log);
}

/// Sets each loop's target to what's `wanted`: those not wanted fade out,
/// and those not playing start, silent, counted in the `log`.
pub fn want(loops: &mut Loops, wanted: &[Wanted], content: &Content, log: &mut SoundLog) {
    for playing in loops.0.values_mut() {
        playing.target = 0.0;
    }
    for wanted in wanted {
        let playing = loops.0.entry(wanted.key).or_insert_with(|| {
            if let Some(sound) = content.sounds.get(wanted.sound as usize) {
                log.note(&sound.id);
            }
            Loop {
                sound: wanted.sound,
                at: wanted.at,
                target: 0.0,
                level: 0.0,
                entity: None,
            }
        });
        playing.target = wanted.volume.clamp(0.0, 1.0);
        playing.at = wanted.at;
    }
}

/// Moves `level` toward `target` by what `seconds` of fading allow.
pub fn fade(level: f32, target: f32, seconds: f32) -> f32 {
    let step = seconds / FADE_SECONDS;
    if level < target {
        (level + step).min(target)
    } else {
        (level - step).max(target)
    }
}

/// Fades each loop toward its target, ends those faded out, and plays
/// each at its level: starting its audio (if there's audio, and its file
/// has loaded) and setting its volume.
fn fade_loops(
    origin: crate::origin::Origin,
    time: Res<Time>,
    content: Res<Content>,
    settings: Res<PlayerSettings>,
    files: Res<SoundFiles>,
    mut loops: ResMut<Loops>,
    mut sinks: Query<&mut AudioSink>,
    mut spatial: Query<(&mut SpatialAudioSink, &mut Transform)>,
    mut commands: Commands,
) {
    let seconds = time.delta_secs();
    loops.0.retain(|_, playing| {
        playing.level = fade(playing.level, playing.target, seconds);
        let over = playing.level <= 0.0 && playing.target <= 0.0;
        if over && let Some(entity) = playing.entity.take() {
            commands.entity(entity).try_despawn();
        }
        !over
    });
    for playing in loops.0.values_mut() {
        let Some(sound) = content.sounds.get(playing.sound as usize) else {
            continue;
        };
        let volume = Volume::Linear(playing.level * sound.volume * settings.0.volume);
        match playing.entity {
            Some(entity) => {
                if let Ok(mut sink) = sinks.get_mut(entity) {
                    sink.set_volume(volume);
                }
                if let Ok((mut sink, mut transform)) = spatial.get_mut(entity) {
                    sink.set_volume(volume);
                    if let Some(at) = playing.at.map(|at| origin.local(at))
                        && transform.translation != at
                    {
                        transform.translation = at;
                    }
                }
            }
            None => {
                // A loop plays its first file; none there, or not loaded
                // yet, nothing (looked for again next frame).
                let Some(audio) = sound.files.first().and_then(|path| files.playable(path)) else {
                    continue;
                };
                let settings = PlaybackSettings::LOOP.with_volume(volume);
                let mut entity = commands.spawn((
                    Name::new(format!("Loop {}", sound.id)),
                    AudioPlayer(audio),
                    DespawnOnExit(GameState::Playing),
                ));
                match playing.at {
                    Some(at) => entity.insert((
                        settings
                            .with_spatial(true)
                            .with_spatial_scale(SpatialScale::new(SPATIAL_SCALE)),
                        Transform::from_translation(origin.local(at)),
                    )),
                    None => entity.insert(settings),
                };
                playing.entity = Some(entity.id());
            }
        }
    }
}

#[cfg(test)]
mod tests;
