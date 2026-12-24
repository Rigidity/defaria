//! What blocks do on a ship (a block's `ship`), and launch pads (its
//! `launch_pad`): see "Ships" in `docs/modding.md`. Finding the ship on a
//! pad, and what its blocks add up to, are `crate::ship`.

use bevy::prelude::*;

use super::{
    BlockState, Content, Property,
    bake::{Mix, fluids_named, hex_color},
    schema::{LaunchPadDef, ShipPartDef},
};

/// The most blocks long, wide or high a launch pad's ships may be: finding
/// one reads every block over its pad.
pub const MAX_SHIP_SIZE: u32 = 32;

/// What a block state does on a ship.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShipPart {
    /// Whether it's the seat the ship is flown from.
    pub seat: bool,
    pub thruster: Option<Thruster>,
    /// How many travellers it keeps alive.
    pub life_support: u32,
}

/// What a thruster does.
#[derive(Debug, Clone, PartialEq)]
pub struct Thruster {
    /// The weight it lifts at a gravity of 1.
    pub lift: f32,
    /// Blocks of fuel for each unit of weight and each step of a trip.
    pub burn: f32,
    /// The fluids it burns, by id.
    pub fuel: Vec<String>,
}

/// A launch pad's block.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchPad {
    /// The most blocks long and wide a pad of it is.
    pub max_size: i32,
    /// How many blocks high its ships are at most.
    pub height: i32,
    /// The colour of the outline around what lifts.
    pub ship_color: Color,
    /// And around what's wrong with it.
    pub problem_color: Color,
}

impl LaunchPad {
    pub(super) fn bake(def: &LaunchPadDef) -> Result<Self, String> {
        for (field, value) in [("max_size", def.max_size), ("height", def.height)] {
            if !(1..=MAX_SHIP_SIZE).contains(&value) {
                return Err(format!(
                    "`{field}` must be 1 to {MAX_SHIP_SIZE}, not {value}"
                ));
            }
        }
        Ok(Self {
            max_size: def.max_size as i32,
            height: def.height as i32,
            ship_color: hex_color("outline.ship", &def.outline.ship)?,
            problem_color: hex_color("outline.problem", &def.outline.problem)?,
        })
    }
}

/// A block's `ship`, checked against its properties, to work out per state.
pub(super) struct ShipMix {
    seat: bool,
    /// Its lift, burn and fuel.
    thruster: Option<(Mix, Mix, Vec<String>)>,
    life_support: u32,
}

impl ShipMix {
    pub(super) fn new(
        def: &ShipPartDef,
        namespace: &str,
        properties: &[Property],
        content: &Content,
    ) -> Result<Self, String> {
        if !def.seat && def.thruster.is_none() && def.life_support == 0 {
            return Err("it does nothing: give it `seat`, `thruster` or `life_support`".into());
        }
        let thruster = (def.thruster.as_ref())
            .map(|thruster| {
                let mix =
                    |field: &str, def| Mix::new(field, field, def, properties, None, content);
                let fuel = fluids_named(thruster.fuel.values(), namespace, content)
                    .map_err(|error| format!("`fuel`: {error}"))?;
                if fuel.is_empty() {
                    return Err("`fuel` names no fluid".into());
                }
                Ok::<_, String>((
                    mix("lift", &thruster.lift)?,
                    mix("burn", &thruster.burn)?,
                    fuel,
                ))
            })
            .transpose()
            .map_err(|error| format!("`thruster`: {error}"))?;
        Ok(Self {
            seat: def.seat,
            thruster,
            life_support: def.life_support,
        })
    }

    /// What the state with these value indices does.
    pub(super) fn value(
        &self,
        properties: &[Property],
        index: &[usize],
        content: &Content,
    ) -> ShipPart {
        ShipPart {
            seat: self.seat,
            thruster: (self.thruster.as_ref()).map(|(lift, burn, fuel)| Thruster {
                lift: lift.value(properties, index, content),
                burn: burn.value(properties, index, content),
                fuel: fuel.clone(),
            }),
            life_support: self.life_support,
        }
    }
}

impl Content {
    /// What `state` does on a ship, beyond its weight.
    pub fn ship_part(&self, state: BlockState) -> Option<&ShipPart> {
        self.state(state).ship.as_deref()
    }

    /// Whether `state` is a ship's seat.
    pub fn is_ship_seat(&self, state: BlockState) -> bool {
        self.ship_part(state).is_some_and(|part| part.seat)
    }

    /// The launch pad `state` is part of.
    pub fn launch_pad(&self, state: BlockState) -> Option<&LaunchPad> {
        self.block_of(state).launch_pad.as_ref()
    }

    /// Whether using `state` shows what a ship adds up to.
    pub fn shows_ship(&self, state: BlockState) -> bool {
        self.is_ship_seat(state) || self.launch_pad(state).is_some()
    }
}
