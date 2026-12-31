//! Particle effects as content: `particles/<name>.json5`, a burst of
//! particles that other content names to show something happening (a
//! reaction's steam). Clients draw them (`defaria_client::particles`).

use bevy::prelude::*;

use super::{
    Content,
    bake::{hex_color, rotation},
    qualify,
    schema::{BlockParticlesDef, GivesOffDef, ParticlesDef},
};

/// A particle effect, baked: how many particles, in what colours, and how
/// they move (see [`ParticlesDef`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleEffect {
    /// Its file's id.
    pub id: String,
    pub count: usize,
    /// None: those of the block it comes off.
    pub colors: Vec<Color>,
    pub unlit: bool,
    pub flutter: Option<f32>,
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
        unlit: def.unlit,
        flutter: def
            .flutter
            .map(|period| check("flutter", period, 0.25..=10.0))
            .transpose()?,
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

/// The effects that come off a block (or a material's blocks), by their
/// index in [`Content::particles`]. None: bits of its texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockParticles {
    /// As it's broken.
    pub broken: Option<u32>,
    /// With each hit that damages it.
    pub hit: Option<u32>,
}

impl BlockParticles {
    /// These, with `other`'s for what these leave out.
    pub fn or(self, other: BlockParticles) -> BlockParticles {
        BlockParticles {
            broken: self.broken.or(other.broken),
            hit: self.hit.or(other.hit),
        }
    }
}

/// Bakes a material's or block's `particles`.
pub fn block_particles(
    def: &BlockParticlesDef,
    namespace: &str,
    content: &Content,
) -> Result<BlockParticles, String> {
    let find = |field: &str, id: &Option<String>| {
        (id.as_ref())
            .map(|id| effect_ref(&format!("particles.{field}"), id, namespace, content))
            .transpose()
    };
    Ok(BlockParticles {
        broken: find("break", &def.broken)?,
        hit: find("hit", &def.hit)?,
    })
}

/// Particles a block gives off for as long as it's there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GivesOff {
    pub puffs: Puffs,
    /// Where they come off, from the block's low corner, as it's turned.
    pub at: Vec3,
    pub air_only: bool,
}

/// How far from the block's low corner, each way, [`GivesOff::at`] may be.
const REACH: std::ops::RangeInclusive<f32> = -1.0..=2.0;

/// Bakes the `gives_off` of a block turned by `rotate`, from mod
/// `namespace`.
pub fn bake_gives_off(
    def: &GivesOffDef,
    rotate: [i32; 3],
    namespace: &str,
    content: &Content,
) -> Result<GivesOff, String> {
    let puffs = bake_puffs("gives_off", &def.particles, def.every, namespace, content)?;
    if let Some(at) = def.at.iter().find(|at| !REACH.contains(at)) {
        let (least, most) = REACH.into_inner();
        return Err(format!(
            "`gives_off.at` has {at}; it must be from {least} to {most}"
        ));
    }
    let middle = Vec3::splat(0.5);
    Ok(GivesOff {
        puffs,
        air_only: def.air_only,
        at: rotation(rotate)? * (Vec3::from(def.at) - middle) + middle,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{BlockState, Direction, test_mod};

    fn def() -> ParticlesDef {
        ParticlesDef {
            count: 8,
            unlit: false,
            flutter: None,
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
        // None: those of the block it comes off.
        let colors = vec![];
        let plain = bake_particles("test:bits", &ParticlesDef { colors, ..def() }).unwrap();
        assert!(plain.colors.is_empty());
        for bad in [
            ParticlesDef {
                flutter: Some(0.0),
                ..def()
            },
            ParticlesDef { count: 0, ..def() },
            ParticlesDef {
                count: MAX_COUNT + 1,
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

    /// A test mod with effects, and what names them.
    fn mod_with(extra: &[(&str, &str)]) -> Content {
        let mut files = vec![
            ("particles/dust.json5", "{ count: 4, life: 1, size: 0.1 }"),
            ("particles/chips.json5", "{ count: 2, life: 1, size: 0.1 }"),
            (
                "materials/chalk.json5",
                r##"{ palette: ["#000000", "#ffffff"], hardness: 1, weight: 1,
                     particles: { break: "dust", hit: "chips" } }"##,
            ),
        ];
        files.extend_from_slice(extra);
        test_mod(&files)
    }

    fn effect(content: &Content, id: &str) -> Option<u32> {
        Some(content.particle_effect(&format!("test:{id}")).unwrap())
    }

    /// A block's own particles, then its materials' for what it leaves
    /// out, then none.
    #[test]
    fn blocks_break_into_their_own_then_their_materials() {
        let content = mod_with(&[(
            "blocks/bust.json5",
            r#"{ model: "quad", textures: { all: "a" }, particles: { break: "chips" },
                 properties: { rock: { materials: ["chalk", "grey"] } } }"#,
        )]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let of = |rock: &str| {
            let state = content.block_state("test:bust", &[("rock", rock)]).unwrap();
            content.state(state).particles
        };
        let chips = effect(&content, "chips");
        assert_eq!(
            of("test:chalk"),
            BlockParticles {
                broken: chips,
                hit: chips
            }
        );
        assert_eq!(
            of("test:grey"),
            BlockParticles {
                broken: chips,
                hit: None
            }
        );
    }

    /// What a state gives off is its last matching variant's, else its
    /// block's, from a point that turns with it.
    #[test]
    fn a_state_gives_off_its_variants_particles_where_its_turned_to() {
        let content = mod_with(&[(
            "blocks/stack.json5",
            r#"{ model: "quad", textures: { all: "a" },
                 properties: { lit: ["no", "yes"], facing: ["north", "west"] },
                 gives_off: { particles: "dust", every: 2 },
                 variants: [
                   { when: { lit: "yes" },
                     gives_off: { particles: "chips", every: 0.5, at: [0.5, 1.25, 0] } },
                   { when: { facing: "west" }, rotate: [0, 90, 0] },
                 ] }"#,
        )]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let of = |lit: &str, facing: &str| {
            let values = [("lit", lit), ("facing", facing)];
            let state = content.block_state("test:stack", &values).unwrap();
            content.state(state).gives_off.unwrap()
        };
        let plain = of("no", "north");
        assert_eq!(Some(plain.puffs.effect), effect(&content, "dust"));
        assert_eq!((plain.puffs.every, plain.at), (2.0, Vec3::splat(0.5)));
        let lit = of("yes", "north");
        assert_eq!(Some(lit.puffs.effect), effect(&content, "chips"));
        assert_eq!((lit.puffs.every, lit.at), (0.5, Vec3::new(0.5, 1.25, 0.0)));
        // North turned to face west.
        assert_eq!(of("yes", "west").at, Vec3::new(0.0, 1.25, 0.5));
        assert_eq!(content.state(BlockState::AIR).gives_off, None);
    }

    /// A slab that gives off particles needs its voxel to itself.
    #[test]
    fn what_gives_off_particles_is_no_half() {
        let content = mod_with(&[
            (
                "models/low.json5",
                r#"{ boxes: [{ from: [0, 0, 0], to: [1, 0.5, 1] }] }"#,
            ),
            (
                "blocks/slab.json5",
                r#"{ model: "low", textures: { all: "a" }, properties: { lit: ["no", "yes"] },
                     variants: [{ when: { lit: "yes" },
                                  gives_off: { particles: "dust", every: 1 } }] }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let half = |lit: &str| {
            let state = content.block_state("test:slab", &[("lit", lit)]).unwrap();
            content.half(state)
        };
        assert_eq!(half("no"), Some(Direction::Down));
        assert_eq!(half("yes"), None);
    }

    /// Mistakes say which field they're in.
    #[test]
    fn mistakes_in_a_blocks_particles_are_reported() {
        let block =
            |fields: &str| format!(r#"{{ model: "quad", textures: {{ all: "a" }}, {fields} }}"#);
        for (fields, expected) in [
            (
                r#"particles: { hit: "none" }"#,
                "`particles.hit`: no particle effect `test:none`",
            ),
            (
                r#"gives_off: { particles: "none", every: 1 }"#,
                "`gives_off.particles`: no particle effect `test:none`",
            ),
            (
                r#"gives_off: { particles: "dust", every: 0 }"#,
                "`gives_off.every`",
            ),
            (
                r#"gives_off: { particles: "dust", every: 1, at: [0, 3, 0] }"#,
                "`gives_off.at` has 3",
            ),
        ] {
            let content = mod_with(&[("blocks/odd.json5", &block(fields))]);
            let errors = content.errors.join("\n");
            assert!(errors.contains(expected), "{expected}: {errors}");
        }
    }
}
