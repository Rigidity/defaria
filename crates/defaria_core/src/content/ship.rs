//! What blocks do on a ship (a block's `ship`), and launch pads and their
//! controls (its `launch_pad` and `launch_control`): see "Ships" in
//! `docs/modding.md`. Finding the ship on a pad, and what its blocks add up
//! to, are `crate::ship`.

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
                let mix = |field: &str, def| Mix::new(field, field, def, properties, None, content);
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

    /// Whether using `state` shows the ship on the launch pad beside it.
    pub fn is_launch_control(&self, state: BlockState) -> bool {
        self.block_of(state).launch_control
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::{TEST_MODS_DIR, block, fixture},
        testing::test_mods,
    };

    #[test]
    fn a_launch_pads_size_and_colors_are_checked() {
        let bake = |size: u32, height: u32, color: &str| {
            let def = format!(
                "{{ max_size: {size}, height: {height}, \
                 outline: {{ ship: \"{color}\", problem: \"#ff0000\" }} }}"
            );
            LaunchPad::bake(&json5::from_str(&def).unwrap())
        };
        let pad = bake(1, 32, "#00ff00").unwrap();
        assert_eq!((pad.max_size, pad.height), (1, 32));
        let colors = [pad.ship_color, pad.problem_color].map(|color| color.to_srgba().to_hex());
        assert_eq!(colors, ["#00FF00", "#FF0000"]);
        let error = bake(0, 5, "#00ff00").unwrap_err();
        assert_eq!(error, "`max_size` must be 1 to 32, not 0");
        let error = bake(5, 33, "#00ff00").unwrap_err();
        assert_eq!(error, "`height` must be 1 to 32, not 33");
        assert!(bake(5, 5, "green").unwrap_err().contains("outline.ship"));
    }

    #[test]
    fn a_ship_part_does_something_and_burns_a_fluid() {
        let part = |def: &str| {
            let def: ShipPartDef = json5::from_str(def).unwrap();
            let mix = ShipMix::new(&def, "fixture", &[], fixture())?;
            Ok::<_, String>(mix.value(&[], &[], fixture()))
        };
        assert!(part("{}").unwrap_err().contains("it does nothing"));
        let thruster = |fuel: &str| {
            part(&format!(
                "{{ thruster: {{ lift: 20, burn: 0.5, fuel: \"{fuel}\" }} }}"
            ))
        };
        let water = thruster("water").unwrap().thruster.unwrap();
        assert_eq!((water.lift, water.burn), (20.0, 0.5));
        assert_eq!(water.fuel, ["fixture:water"]);
        // Every fluid with the tag.
        let any = thruster("#tankable").unwrap().thruster.unwrap();
        assert!(any.fuel.len() > 1 && any.fuel.contains(&"fixture:water".into()));
        assert!(
            thruster("stone")
                .unwrap_err()
                .starts_with("`thruster`: `fuel`")
        );
        assert!(thruster("#nothing").is_err());
    }

    /// The fixture's thruster lifts by its metal.
    #[test]
    fn a_thrusters_lift_can_come_from_its_material() {
        let lift = |metal: &str| {
            let state = fixture()
                .block_state("fixture:thruster", &[("metal", metal)])
                .unwrap();
            let part = fixture().ship_part(state).unwrap();
            part.thruster.as_ref().unwrap().lift
        };
        let hardness = |metal: &str| fixture().materials[metal].hardness;
        for metal in ["fixture:iron", "fixture:copper"] {
            assert_eq!(lift(metal), 50.0 * hardness(metal));
        }
        assert_ne!(lift("fixture:iron"), lift("fixture:copper"));
        assert!(fixture().ship_part(block("planks")).is_none());
    }

    /// A slab-shaped seat keeps its voxel to itself: sharing it, it'd be a
    /// state that's no seat.
    #[test]
    fn a_seat_never_shares_its_voxel() {
        let slab = |half: &str| {
            let id = "fixture:slab(fixture:planks)";
            fixture().block_state(id, &[("half", half)]).unwrap()
        };
        assert!(fixture().combine(slab("bottom"), slab("top")).is_some());
        assert!(fixture().combine(block("ship_seat"), slab("top")).is_none());
        assert!(fixture().combine(slab("top"), block("ship_seat")).is_none());
    }

    #[test]
    fn a_launch_pads_controls_do_nothing_else() {
        for other in [
            "machine: { slots: { items: 1 } }",
            "ship: { seat: true }",
            r##"launch_pad: { max_size: 5, height: 5, outline: { ship: "#fff", problem: "#f00" } }"##,
        ] {
            let both = format!(
                r#"{{
                    model: "fixture:cube",
                    textures: {{ all: "fixture:stone" }},
                    launch_control: true,
                    {other},
                }}"#
            );
            let content = Content::from_mods(test_mods(&[("blocks/both.json5", &both)]));
            let errors = content.errors.join("\n");
            assert!(
                errors.contains("a block with `launch_control` can't be"),
                "{other}: {errors}"
            );
        }
    }

    #[test]
    fn a_launch_pad_does_nothing_else() {
        let pad = r##"{
            model: "fixture:cube",
            textures: { all: "fixture:stone" },
            launch_pad: { max_size: 5, height: 5, outline: { ship: "#ffffff", problem: "#ff0000" } },
            ship: { seat: true },
        }"##;
        let content = Content::from_mods(test_mods(&[("blocks/both.json5", pad)]));
        let errors = content.errors.join("\n");
        assert!(
            errors.contains("a `launch_pad` can't be a `ship` part or a `machine`"),
            "{errors}"
        );
        assert!(content.default_state("test:both").is_none());
    }

    #[test]
    fn home_and_near_world_share_a_chart_and_only_the_trial_has_sample_ships() {
        use crate::content::{MODS_DIR, TRIAL_MODS_DIR};
        let mut base = Content::load(MODS_DIR);
        assert!(base.errors.is_empty(), "{:#?}", base.errors);
        assert_eq!(base.planet().unwrap().id, "defaria:home");
        let chart = base.star_system().unwrap().id.clone();
        assert!(base.default_state("defaria:thruster").is_some());
        for id in ["defaria:home", "defaria:near"] {
            base.set_planet(id).unwrap();
            assert!(base.planet().unwrap().space.is_some());
            assert_eq!(base.star_system().unwrap().id, chart);
        }
        let mut trial = Content::load(TRIAL_MODS_DIR);
        assert!(trial.errors.is_empty(), "{:#?}", trial.errors);
        assert_eq!(trial.planet().unwrap().id, "defaria:home");
        for id in ["ship:far", "ship:yard"] {
            assert!(base.set_planet(id).is_err());
            trial.set_planet(id).unwrap();
        }
        assert!(
            Content::load(TEST_MODS_DIR)
                .default_state("defaria:thruster")
                .is_none()
        );
    }

    /// The stocked scene places a cabin and pad. A survival player also
    /// needs to discover and make both sets of hardware from the workshop.
    #[test]
    fn hand_recipes_cover_both_launch_sites_and_the_cabin() {
        use crate::{
            crafting::plan_known,
            recipe_knowledge::{Known, known_recipes},
        };
        use std::collections::BTreeMap;

        let content = &Content::load(crate::content::MODS_DIR);
        let item = |id| content.default_item(id).unwrap();
        let mut stock = BTreeMap::from([
            (item("defaria:alloy_plate"), 22),
            (item("defaria:smooth_stone"), 8),
            (item("defaria:planks"), 3),
            (item("defaria:machine_casing"), 1),
            (item("defaria:motor"), 1),
            (item("defaria:pipe"), 2),
            (item("defaria:circuit"), 1),
            (item("defaria:glass"), 2),
            (item("defaria:ribbon_grass"), 4),
        ]);
        let known = known_recipes(content, &stock.keys().copied().collect(), &default());
        for (id, batches, per_batch) in [
            ("defaria:launch_pad", 8, 4),
            ("defaria:ship_seat", 1, 1),
            ("defaria:life_support", 1, 1),
            ("defaria:fuel_mixer", 1, 1),
        ] {
            let plan = plan_known(
                content,
                &stock,
                content.recipe(id).unwrap(),
                batches,
                Known::Only(&known),
            );
            assert_eq!(plan.units, batches, "{id}");
            let outputs: Vec<_> = plan
                .steps
                .iter()
                .filter(|s| s.last)
                .flat_map(|s| s.outputs.iter().copied())
                .collect();
            assert_eq!(
                outputs,
                vec![(item(id), per_batch); batches as usize],
                "{id}"
            );
            for (ingredient, n) in plan.taken() {
                *stock.get_mut(&ingredient).unwrap() -= n;
            }
        }
        assert!(stock.values().all(|&left| left == 0));
    }

    #[test]
    fn a_harvest_still_teaches_dye_and_paste_alongside_food() {
        use crate::recipe_knowledge::known_recipes;
        let content = &Content::load(crate::content::MODS_DIR);
        let flower = content
            .item("defaria:cinderbloom")
            .unwrap()
            .state(&[("color", "defaria:yellow")])
            .unwrap();
        let duskbell = content.default_item("defaria:duskbell").unwrap();
        let honeybell = content.default_item("defaria:honeybell").unwrap();
        let known = known_recipes(content, &[flower, duskbell, honeybell].into(), &default());
        for id in [
            "defaria:bloom[color=defaria:yellow]",
            "defaria:duskbell",
            "defaria:glow_paste",
            "defaria:roasted_blooms[color=defaria:yellow]",
            "defaria:roasted_duskbells",
            "defaria:honeybell",
            "defaria:roasted_honeybells",
        ] {
            assert!(known.contains(id), "{id}");
        }
        // Each way to cook a pair must fit in the one furnace input.
        // Two different flowers cannot share that slot.
        let red = content.default_item("defaria:cinderbloom").unwrap();
        for (id, expected) in [
            ("defaria:roasted_blooms[color=defaria:yellow]", flower),
            ("defaria:roasted_duskbells", duskbell),
            ("defaria:roasted_honeybells", honeybell),
        ] {
            let recipe = content.recipe(id).unwrap();
            for item in [flower, duskbell, honeybell, red] {
                assert_eq!(
                    recipe.inputs.iter().any(|input| input.takes(item)),
                    item == expected
                );
            }
        }
        // The press also needs Luma wire.
        let circuit = "defaria:press_glow_circuit";
        assert!(!known.contains(circuit));
        let wire = content.default_item("defaria:wire").unwrap();
        assert!(known_recipes(content, &[wire, duskbell].into(), &default()).contains(circuit));
    }
}
