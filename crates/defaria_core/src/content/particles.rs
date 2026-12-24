//! Particle effects as content: `particles/<name>.json5`, a burst of
//! particles that other content names to show something happening (a
//! reaction's steam). Clients draw them (`defaria_client::particles`).

use bevy::prelude::*;

use super::{Content, bake::hex_color, qualify, schema::ParticlesDef};

/// A particle effect, baked: how many particles, in what colours, and how
/// they move (see [`ParticlesDef`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleEffect {
    /// Its file's id.
    pub id: String,
    pub count: usize,
    pub colors: Vec<Color>,
    pub spread: f32,
    pub speed: f32,
    pub lift: f32,
    pub gravity: f32,
    pub life: f32,
    pub size: f32,
}

/// The most particles one effect may make at once.
pub const MAX_COUNT: usize = 64;

/// Bakes a particle effect.
pub fn bake_particles(id: &str, def: &ParticlesDef) -> Result<ParticleEffect, String> {
    if !(1..=MAX_COUNT).contains(&def.count) {
        return Err(format!(
            "`count` is {}; it must be 1 to {MAX_COUNT}",
            def.count
        ));
    }
    if def.colors.is_empty() {
        return Err("`colors` is empty; give at least one".into());
    }
    let colors = def
        .colors
        .iter()
        .map(|text| hex_color("colors", text))
        .collect::<Result<Vec<_>, _>>()?;
    let check = |field: &str, value: f32, range: std::ops::RangeInclusive<f32>| {
        if range.contains(&value) {
            Ok(value)
        } else {
            Err(format!(
                "`{field}` is {value}; it must be from {} to {}",
                range.start(),
                range.end()
            ))
        }
    };
    Ok(ParticleEffect {
        id: id.into(),
        count: def.count,
        colors,
        spread: check("spread", def.spread, 0.0..=4.0)?,
        speed: check("speed", def.speed, 0.0..=20.0)?,
        lift: check("lift", def.lift, -20.0..=20.0)?,
        gravity: check("gravity", def.gravity, -50.0..=50.0)?,
        life: check("life", def.life, 0.05..=10.0)?,
        size: check("size", def.size, 0.01..=2.0)?,
    })
}

/// The particle effect `id` names, from mod `namespace`, for the field
/// `field` (in errors), by its index in [`Content::particles`]: it must be
/// loaded.
pub fn effect_ref(
    field: &str,
    id: &str,
    namespace: &str,
    content: &Content,
) -> Result<u32, String> {
    let id = qualify(id, namespace).map_err(|error| format!("`{field}`: {error}"))?;
    content
        .particle_effect(&id)
        .ok_or_else(|| format!("`{field}`: no particle effect `{id}`"))
}

/// A particle effect that comes off something over and over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Puffs {
    /// The effect, by its index in [`Content::particles`].
    pub effect: u32,
    /// Seconds between one burst of it and the next.
    pub every: f32,
}

/// The least and most seconds between two of [`Puffs`]' bursts.
const EVERY: std::ops::RangeInclusive<f32> = 0.05..=60.0;

/// Bakes the `particles` and `every` of `field`, from mod `namespace`.
pub fn bake_puffs(
    field: &str,
    particles: &str,
    every: f32,
    namespace: &str,
    content: &Content,
) -> Result<Puffs, String> {
    let effect = effect_ref(&format!("{field}.particles"), particles, namespace, content)?;
    if !EVERY.contains(&every) {
        let (least, most) = EVERY.into_inner();
        return Err(format!(
            "`{field}.every` of {every}: it's {least} to {most} seconds"
        ));
    }
    Ok(Puffs { effect, every })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> ParticlesDef {
        ParticlesDef {
            count: 8,
            colors: vec!["#ffffff".into(), "#808080".into()],
            spread: 0.3,
            speed: 0.5,
            lift: 1.0,
            gravity: -0.5,
            life: 1.0,
            size: 0.2,
        }
    }

    #[test]
    fn effects_bake_and_check_their_numbers() {
        let effect = bake_particles("test:steam", &def()).unwrap();
        assert_eq!(effect.count, 8);
        assert_eq!(
            effect.colors[1],
            Color::from(Srgba::hex("#808080").unwrap())
        );
        for bad in [
            ParticlesDef { count: 0, ..def() },
            ParticlesDef {
                count: MAX_COUNT + 1,
                ..def()
            },
            ParticlesDef {
                colors: vec![],
                ..def()
            },
            ParticlesDef {
                colors: vec!["steam".into()],
                ..def()
            },
            ParticlesDef { life: 0.0, ..def() },
            ParticlesDef {
                size: f32::NAN,
                ..def()
            },
        ] {
            assert!(bake_particles("test:bad", &bad).is_err(), "{bad:?}");
        }
    }
}
