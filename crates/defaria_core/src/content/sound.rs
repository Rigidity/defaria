//! Sound effects as content: `sounds/<name>.json5`, a sound with
//! variants (`.ogg` files in the mod) picked at random and its pitch
//! varied a little, what blocks sound like (`sounds` on materials and
//! blocks), and what the engine's own events sound like (a sound's
//! `plays`, [`GameSound`](super::GameSound)). Clients play them
//! (`defaria_client::sound`); for the engine's events and what scripts
//! play, the server says which was heard and where (`effect::SoundAt`).

use std::collections::BTreeSet;

use bevy::platform::collections::HashMap;

use super::{
    Content, qualify,
    schema::{BlockSoundsDef, SoundDef},
};

/// A sound effect, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    /// Its file's id.
    pub id: String,
    /// The asset paths of its variants that are there: one plays at
    /// random. Empty, it plays nothing (but still counts as played, for
    /// headless runs and tests).
    pub files: Vec<String>,
    /// How loud, 0 to 1.
    pub volume: f32,
    /// How far its pitch varies each way, as a share.
    pub pitch: f32,
}

/// The most a sound's pitch may vary each way.
pub const MAX_PITCH: f32 = 0.5;

/// Bakes a sound. `files` is every sound file, by asset path, and `dirs`
/// each mod's folder by namespace. A variant whose file isn't there is
/// left out and reported in the problems, so it plays the rest, or
/// nothing.
pub fn bake_sound(
    id: &str,
    def: &SoundDef,
    namespace: &str,
    dirs: &HashMap<String, String>,
    files: &BTreeSet<String>,
) -> Result<(Sound, Vec<String>), String> {
    if !(0.0..=1.0).contains(&def.volume) {
        return Err(format!("`volume` is {}; it must be 0 to 1", def.volume));
    }
    if !(0.0..=MAX_PITCH).contains(&def.pitch) {
        return Err(format!(
            "`pitch` is {}; it must be 0 to {MAX_PITCH}",
            def.pitch
        ));
    }
    let mut problems = Vec::new();
    let mut present = Vec::new();
    for file in &def.files {
        let qualified = qualify(file, namespace)?;
        let (file_mod, name) = qualified
            .split_once(':')
            .ok_or_else(|| format!("sound file `{file}` has no mod"))?;
        let dir = dirs
            .get(file_mod)
            .ok_or_else(|| format!("sound file `{file}`: no mod `{file_mod}` is loaded"))?;
        let path = format!("{dir}/sounds/{name}.ogg");
        if files.contains(&path) {
            present.push(path);
        } else {
            problems.push(format!("there's no {path}; that variant plays nothing"));
        }
    }
    Ok((
        Sound {
            id: id.into(),
            files: present,
            volume: def.volume,
            pitch: def.pitch,
        },
        problems,
    ))
}

/// The sound `id` names, from mod `namespace`, for the field `field`
/// (in errors): it must be loaded.
pub fn sound_ref(field: &str, id: &str, namespace: &str, content: &Content) -> Result<u32, String> {
    let id = qualify(id, namespace).map_err(|error| format!("`{field}`: {error}"))?;
    content
        .sound(&id)
        .ok_or_else(|| format!("`{field}`: no sound `{id}`"))
}

/// Something that happens to a block that makes a sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockSound {
    /// It's broken.
    Break,
    /// It's placed.
    Place,
    /// A blow while it's mined.
    Hit,
    /// A footstep on it.
    Step,
}

/// What a block (or material) sounds like: a sound, by its index in
/// [`Content::sounds`], for each [`BlockSound`] it has one for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockSounds {
    pub broken: Option<u32>,
    pub place: Option<u32>,
    pub hit: Option<u32>,
    pub step: Option<u32>,
}

impl BlockSounds {
    /// The sound for `event`, if it has one.
    pub fn get(&self, event: BlockSound) -> Option<u32> {
        match event {
            BlockSound::Break => self.broken,
            BlockSound::Place => self.place,
            BlockSound::Hit => self.hit,
            BlockSound::Step => self.step,
        }
    }

    /// These, with `other`'s for what these leave out.
    pub fn or(self, other: BlockSounds) -> BlockSounds {
        BlockSounds {
            broken: self.broken.or(other.broken),
            place: self.place.or(other.place),
            hit: self.hit.or(other.hit),
            step: self.step.or(other.step),
        }
    }
}

/// Bakes a material's or block's `sounds`: each a sound that must be
/// there, `all` filling what the rest leave out.
pub fn block_sounds(
    def: &BlockSoundsDef,
    namespace: &str,
    content: &Content,
) -> Result<BlockSounds, String> {
    let find = |field: &str, id: &Option<String>| -> Result<Option<u32>, String> {
        id.as_ref()
            .map(|id| {
                let id = qualify(id, namespace)?;
                content
                    .sound(&id)
                    .ok_or_else(|| format!("`sounds.{field}`: no sound `{id}`"))
            })
            .transpose()
    };
    let all = find("all", &def.all)?;
    Ok(BlockSounds {
        broken: find("break", &def.broken)?.or(all),
        place: find("place", &def.place)?.or(all),
        hit: find("hit", &def.hit)?.or(all),
        step: find("step", &def.step)?.or(all),
    })
}

#[cfg(test)]
mod tests;
