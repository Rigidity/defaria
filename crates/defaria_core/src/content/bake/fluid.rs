//! Fluid blocks: their amounts, and the box they're drawn as.

use bevy::prelude::*;

use super::{Def, model::model};
use crate::content::sound::sound_ref;
use crate::{
    content::{
        Content, FULL_FLUID, Fluid, Model,
        schema::{BlockDef, FluidDef, ModelDef},
    },
    fluid::MIN_RIPPLE,
};

/// The box every fluid is drawn as (`fluid_box.json5`), built into the
/// engine rather than taken from a mod.
pub(super) fn fluid_box() -> &'static Model {
    static BOX: std::sync::LazyLock<Model> = std::sync::LazyLock::new(|| {
        let def: ModelDef = json5::from_str(include_str!("../fluid_box.json5"))
            .expect("the fluid box is valid JSON5");
        model(&Def {
            id: "fluid box".into(),
            namespace: String::new(),
            file: "src/content/fluid_box.json5".into(),
            def,
        })
        .expect("the fluid box is a valid model")
    });
    &BOX
}

/// A block's `fluid_room`, in [`FULL_FLUID`] units.
pub(super) fn fluid_room(def: &BlockDef) -> Result<u16, String> {
    let Some(room) = def.fluid_room else {
        return Ok(0);
    };
    if def.fluid.is_some() {
        return Err("a fluid can't have `fluid_room`".into());
    }
    if !(0.0..=1.0).contains(&room) {
        return Err(format!(
            "`fluid_room` is {room}; it must be from 0 to 1 block"
        ));
    }
    Ok((room * FULL_FLUID as f32).round() as u16)
}

/// A block's `fluid`, with its amounts turned from blocks into
/// [`FULL_FLUID`] units.
pub(super) fn bake_fluid(
    def: &FluidDef,
    namespace: &str,
    content: &Content,
) -> Result<Fluid, String> {
    let units = |name: &str, blocks: f32| -> Result<u16, String> {
        if !(0.0..=1.0).contains(&blocks) {
            return Err(format!(
                "fluid `{name}` is {blocks}; it must be from 0 to 1 block"
            ));
        }
        Ok((blocks * FULL_FLUID as f32).round() as u16)
    };
    if !(def.rate > 0.0 && def.rate.is_finite()) {
        return Err(format!("fluid `rate` is {}; it must be above 0", def.rate));
    }
    if !(def.speed > 0.0 && def.speed.is_finite()) {
        return Err(format!(
            "fluid `speed` is {}; it must be above 0",
            def.speed
        ));
    }
    if !(0.0..=1.0).contains(&def.move_speed) {
        return Err(format!(
            "fluid `move_speed` is {}; it must be from 0 to 1",
            def.move_speed
        ));
    }
    if !(def.view.distance > 0.0 && def.view.distance.is_finite()) {
        return Err(format!(
            "fluid view `distance` is {}; it must be above 0",
            def.view.distance
        ));
    }
    if !(0.0..=1.0).contains(&def.evaporation) {
        return Err(format!(
            "fluid `evaporation` is {}; it must be from 0 to 1 block a second",
            def.evaporation
        ));
    }
    if let Some(temperature) = def.temperature
        && !(temperature.is_finite() && temperature >= 0.0)
    {
        return Err(format!(
            "fluid `temperature` is {temperature}; it must be at least 0 (kelvin)"
        ));
    }
    if let Some(density) = def.density
        && !(density.is_finite() && density > 0.0)
    {
        return Err(format!("fluid `density` is {density}; it must be above 0"));
    }
    let ripple = units("ripple", def.ripple)?;
    if ripple < MIN_RIPPLE {
        return Err(format!(
            "fluid `ripple` is {}; it must be at least {}, so that levelling off ends",
            def.ripple,
            MIN_RIPPLE as f32 / FULL_FLUID as f32
        ));
    }
    let color = Srgba::hex(&def.view.color)
        .map_err(|_| format!("`{}` isn't a hex color", def.view.color))?;
    Ok(Fluid {
        rate: def.rate,
        speed: def.speed,
        fall: units("fall", def.fall)?.max(1),
        film: units("film", def.film)?,
        ripple,
        move_speed: def.move_speed,
        view_color: color.into(),
        view_distance: def.view.distance,
        evaporation: def.evaporation,
        temperature: def.temperature,
        density: def.density,
        sound: (def.sound.as_ref())
            .map(|sound| sound_ref("fluid.sound", sound, namespace, content))
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{BlockState, bake::test_util::*, test_mod as content};

    /// A fluid's amounts are turned from blocks into thousandths, and a
    /// `fall` too small to move anything moves one.
    #[test]
    fn fluid_amounts_are_baked_to_thousandths() {
        let content = content(&[(
            "blocks/pool.json5",
            r##"{ textures: { all: "a" }, fluid: {
                rate: 4, speed: 10, fall: 0.0001, film: 0.25, ripple: 0.05, move_speed: 0.3,
                view: { color: "#102030", distance: 3 },
            } }"##,
        )]);
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let state = content.state(content.default_state("test:pool").unwrap());
        let fluid = state.fluid.as_ref().unwrap();
        assert_eq!((fluid.fall, fluid.film, fluid.ripple), (1, 250, 50));
        assert_eq!(fluid.speed, 10.0);
        assert_eq!(
            (fluid.rate, fluid.move_speed, fluid.view_distance),
            (4.0, 0.3, 3.0)
        );
        assert_eq!(fluid.view_color, Srgba::hex("#102030").unwrap().into());
        assert_eq!(fluid.evaporation, 0.0, "it doesn't, unless it says so");
    }

    /// `density` is above 0, and none unless it's given.
    #[test]
    fn density_is_above_none() {
        let pool = |density: &str| {
            content(&[(
                "blocks/pool.json5",
                &format!(
                    r##"{{ textures: {{ all: "a" }}, fluid: {{
                        rate: 4, speed: 10, fall: 1, film: 0.25, ripple: 0.05, move_speed: 0.3,
                        view: {{ color: "#102030", distance: 3 }}, {density}
                    }} }}"##
                ),
            )])
        };
        for (given, baked) in [("", None), ("density: 850", Some(850.0))] {
            let content = pool(given);
            assert!(content.errors.is_empty(), "{}", errors(&content));
            let state = content.state(content.default_state("test:pool").unwrap());
            assert_eq!(state.fluid.as_ref().unwrap().density, baked);
        }
        for bad in ["density: 0", "density: -1", "density: Infinity"] {
            let error = errors(&pool(bad));
            assert!(error.contains("`density`"), "{bad}: {error}");
        }
    }

    /// `evaporation` is a rate from 0 to 1 block a second.
    #[test]
    fn evaporation_is_a_rate_within_a_block_a_second() {
        let pool = |evaporation: &str| {
            content(&[(
                "blocks/pool.json5",
                &format!(
                    r##"{{ textures: {{ all: "a" }}, fluid: {{
                        rate: 4, speed: 10, fall: 1, film: 0.25, ripple: 0.05, move_speed: 0.3,
                        view: {{ color: "#102030", distance: 3 }}, evaporation: {evaporation},
                    }} }}"##
                ),
            )])
        };
        let content = pool("0.002");
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let state = content.state(content.default_state("test:pool").unwrap());
        assert_eq!(state.fluid.as_ref().unwrap().evaporation, 0.002);
        for bad in ["-0.1", "2"] {
            let error = errors(&pool(bad));
            assert!(error.contains("`evaporation`"), "{bad}: {error}");
        }
    }

    /// `fluid_room` is baked to thousandths of a block, from 0 to 1, and
    /// a fluid can't have one. Air has a whole block's; the fixture's
    /// slabs half and its plants all of it.
    #[test]
    fn fluid_room_is_baked_and_checked() {
        let content = content(&[
            (
                "blocks/half.json5",
                r#"{ model: "quad", textures: { all: "a" }, fluid_room: 0.5 }"#,
            ),
            (
                "blocks/over.json5",
                r#"{ model: "quad", textures: { all: "a" }, fluid_room: 1.5 }"#,
            ),
            (
                "blocks/wet.json5",
                &format!(r#"{{ textures: {{ all: "a" }}, fluid_room: 0.5, {TEST_FLUID} }}"#),
            ),
        ]);
        let half = content.default_state("test:half").unwrap();
        assert_eq!(content.state(half).fluid_room, 500);
        assert!(content.block("test:over").is_none() && content.block("test:wet").is_none());
        let errors = errors(&content);
        assert!(errors.contains("`fluid_room` is 1.5"), "{errors}");
        assert!(
            errors.contains("a fluid can't have `fluid_room`"),
            "{errors}"
        );
        assert_eq!(content.state(BlockState::AIR).fluid_room, FULL_FLUID);
        let base = crate::content::fixture();
        let room = |id: &str| base.state(base.default_state(id).unwrap()).fluid_room;
        assert_eq!(room("fixture:slab(fixture:stone)"), 500);
        assert_eq!(room("fixture:slab(fixture:planks)"), 500);
        for plant in [
            "tuft",
            "daisy",
            "tulip",
            "bluebell",
            "fern",
            "mushroom",
            "dead_bush",
        ] {
            assert_eq!(room(&format!("fixture:{plant}")), FULL_FLUID, "{plant}");
        }
        assert_eq!(room("fixture:stone"), 0);
    }
}
