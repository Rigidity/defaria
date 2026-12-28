//! Reactions as content: `reactions/<name>.json5`, what two fluids do
//! where they meet (see "Reactions" in `docs/modding.md`). Flow carries
//! them out (`fluid::flow`).

use super::{BlockState, Content, FULL_FLUID, qualify, schema::ReactionDef};

/// What two fluids do where they meet, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Reaction {
    /// Its file's id.
    pub id: String,
    /// The fluid block whose voxel is used up whole, as an index into
    /// [`Content::blocks`].
    pub fluid: usize,
    /// The fluid block it meets.
    pub with: usize,
    /// What `fluid`'s voxel turns into, if it holds at least `at_least`.
    pub makes: BlockState,
    /// In thousandths of a block, as fluid amounts are.
    pub at_least: u16,
    /// How much of `with`'s voxel it uses up for each block of `fluid`, in
    /// thousandths.
    pub uses: u16,
    /// The particle effect shown where they meet, as an index into
    /// [`Content::particles`].
    pub particles: Option<u32>,
}

/// How a fluid sinks through a lighter one (see [`Content::sinks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sinks {
    /// How much of it weighs as much as a block of the lighter one, rounded
    /// up, in thousandths of a block.
    pub needs: u16,
    /// The lighter one's `film`: thinner than that, it doesn't spread.
    pub film: u16,
    /// The heavier one's `ripple`: it flows until it's level to within that.
    pub ripple: u16,
}

impl Sinks {
    /// How little of the heavier one is left in a voxel where it has run out: a few times
    /// its `ripple`, which add up along the way out.
    pub fn dregs(self) -> u16 {
        self.ripple.saturating_mul(4)
    }
}

/// Bakes a reaction from mod `namespace`.
pub fn bake_reaction(
    id: &str,
    namespace: &str,
    def: &ReactionDef,
    content: &Content,
) -> Result<Reaction, String> {
    let fluid = |field: &str, reference: &str| {
        let id = qualify(reference, namespace)?;
        let index = content
            .block_index
            .get(&id)
            .copied()
            .ok_or_else(|| format!("`{field}`: no block `{id}`"))?;
        let block = &content.blocks[index];
        if !content.state(block.default_state()).is_fluid() {
            return Err(format!("`{field}`: `{id}` isn't a fluid"));
        }
        Ok(index)
    };
    let amount = |field: &str, blocks: f32| {
        if !(0.0..=1.0).contains(&blocks) {
            return Err(format!(
                "`{field}` is {blocks}; it must be from 0 to 1 block"
            ));
        }
        Ok((blocks * FULL_FLUID as f32).round() as u16)
    };
    let (with, fluid) = (fluid("with", &def.with)?, fluid("fluid", &def.fluid)?);
    if with == fluid {
        return Err("`fluid` and `with` are the same fluid".into());
    }
    let makes_id = qualify(&def.makes, namespace)?;
    let makes = content
        .default_state(&makes_id)
        .ok_or_else(|| format!("`makes`: no block `{makes_id}`"))?;
    if makes.is_air() || content.state(makes).is_fluid() {
        return Err(format!("`makes`: `{makes_id}` isn't a solid block"));
    }
    let particles = (def.particles.as_ref())
        .map(|id| super::particles::effect_ref("particles", id, namespace, content))
        .transpose()?;
    Ok(Reaction {
        id: id.into(),
        particles,
        fluid,
        with,
        makes,
        at_least: amount("at_least", def.at_least)?,
        uses: amount("uses", def.uses)?,
    })
}

impl Content {
    /// Adds a reaction, unless the same two fluids already react.
    pub(super) fn add_reaction(&mut self, reaction: Reaction) -> Result<(), String> {
        let pair = (reaction.fluid, reaction.with);
        if let Some(&other) = self.reaction_index.get(&pair) {
            return Err(format!(
                "these two fluids already react, in `{}`",
                self.reactions[other].id
            ));
        }
        let index = self.reactions.len();
        self.reaction_index.insert(pair, index);
        self.reaction_index.insert((pair.1, pair.0), index);
        self.reactions.push(reaction);
        Ok(())
    }

    /// What fluids `a` and `b` (block states) do where they meet, either
    /// way round; `None` if they don't react.
    pub fn reaction(&self, a: BlockState, b: BlockState) -> Option<&Reaction> {
        let pair = (self.state(a).block, self.state(b).block);
        self.reaction_index
            .get(&pair)
            .map(|&index| &self.reactions[index])
    }

    /// How fluid `a` sinks through fluid `b` (block states), which floats on
    /// it, if it does. They must both have a `density`, `a`'s be more, and
    /// they mustn't react.
    pub fn sinks(&self, a: BlockState, b: BlockState) -> Option<Sinks> {
        let fluid = |state| self.state(state).fluid.as_ref();
        let (heavy, light) = (fluid(a)?, fluid(b)?);
        let (weight, lighter) = (heavy.density?, light.density?);
        (weight > lighter && self.reaction(a, b).is_none()).then(|| Sinks {
            needs: (f32::from(FULL_FLUID) * lighter / weight).ceil() as u16,
            film: light.film,
            ripple: heavy.ripple,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{block, fixture, test_mod};

    /// The fixture's lava turns to stone where it meets water, either
    /// way round, using up a quarter of a block of the water.
    #[test]
    fn lava_and_water_react_into_stone() {
        let content = fixture();
        for (a, b) in [("lava", "water"), ("water", "lava")] {
            let reaction = content.reaction(block(a), block(b)).expect("they react");
            assert_eq!(reaction.fluid, content.state(block("lava")).block);
            assert_eq!(reaction.with, content.state(block("water")).block);
            assert_eq!(reaction.makes, block("stone"));
            assert_eq!(reaction.at_least, FULL_FLUID / 2);
            assert_eq!(reaction.uses, FULL_FLUID / 4);
        }
        assert!(content.reaction(block("water"), block("water")).is_none());
    }

    /// A fluid sinks only through a lighter one: both must say how dense
    /// they are, their blocks' weights don't count, and what reacts, reacts.
    #[test]
    fn denser_fluids_sink_through_lighter_ones() {
        let content = fixture();
        let sinks = Sinks {
            needs: 850,
            film: 125,
            ripple: 2,
        };
        assert_eq!(content.sinks(block("water"), block("oil")), Some(sinks));
        assert_eq!(content.sinks(block("oil"), block("water")), None);
        assert_eq!(content.sinks(block("water"), block("water")), None);
        let weight = |id| content.state(block(id)).weight;
        assert_eq!(weight("water"), weight("oil"));
        // Lava weighs more than either, but says nothing of its density.
        assert!(weight("lava") > weight("oil"));
        for other in ["oil", "water"] {
            assert_eq!(content.sinks(block("lava"), block(other)), None);
            assert_eq!(content.sinks(block(other), block("lava")), None);
        }
        let fluid = |density: f32| {
            format!(
                r##"{{ textures: {{ all: "a" }}, fluid: {{
                    rate: 4, speed: 10, fall: 1, film: 0.25, ripple: 0.05, move_speed: 0.3,
                    view: {{ color: "#102030", distance: 3 }}, density: {density},
                }} }}"##
            )
        };
        let reacts = r#"{
            fluid: "mercury", with: "brine", makes: "slag", at_least: 0, uses: 0,
        }"#;
        let content = test_mod(&[
            ("blocks/mercury.json5", &fluid(13_500.0)),
            ("blocks/acid.json5", &fluid(1_800.0)),
            ("blocks/brine.json5", &fluid(1_800.0)),
            (
                "blocks/slag.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            ("reactions/a.json5", reacts),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let at = |id| content.default_state(id).unwrap();
        // (A block of the acid: 133.3 of mercury.)
        let sinks = |a, b| content.sinks(at(a), at(b)).map(|sinks| sinks.needs);
        assert_eq!(sinks("test:mercury", "test:acid"), Some(134));
        assert_eq!(sinks("test:mercury", "test:brine"), None, "they react");
        assert_eq!(sinks("test:acid", "test:brine"), None, "as dense");
    }

    fn def(fluid: &str, with: &str, makes: &str, at_least: f32, uses: f32) -> ReactionDef {
        ReactionDef {
            fluid: fluid.into(),
            with: with.into(),
            makes: makes.into(),
            at_least,
            uses,
            particles: None,
        }
    }

    /// Reactions only between two different fluids, making a solid block,
    /// with amounts within a block; anything else is an error naming what's
    /// wrong.
    #[test]
    fn bad_reactions_are_errors() {
        let content = fixture();
        let bake = |def: ReactionDef| bake_reaction("test:r", "fixture", &def, content);
        assert!(bake(def("lava", "water", "stone", 0.5, 0.25)).is_ok());
        for (bad, says) in [
            (def("stone", "water", "stone", 0.5, 0.25), "isn't a fluid"),
            (def("lava", "lava", "stone", 0.5, 0.25), "the same fluid"),
            (
                def("lava", "water", "water", 0.5, 0.25),
                "isn't a solid block",
            ),
            (def("lava", "water", "air", 0.5, 0.25), "no block"),
            (def("lava", "nothing", "stone", 0.5, 0.25), "no block"),
            (def("lava", "water", "stone", 1.5, 0.25), "`at_least`"),
            (def("lava", "water", "stone", 0.5, -1.0), "`uses`"),
            (
                ReactionDef {
                    particles: Some("nothing".into()),
                    ..def("lava", "water", "stone", 0.5, 0.25)
                },
                "no particle effect `fixture:nothing`",
            ),
        ] {
            let error = bake(bad.clone()).unwrap_err();
            assert!(error.contains(says), "{bad:?}: {error}");
        }
    }

    /// A second reaction between the same two fluids, either way round,
    /// is an error.
    #[test]
    fn two_fluids_react_one_way_only() {
        let mut content = fixture().clone();
        let again = bake_reaction(
            "test:again",
            "fixture",
            &def("water", "lava", "stone", 0.5, 0.25),
            &content,
        )
        .unwrap();
        let error = content.add_reaction(again).unwrap_err();
        assert!(error.contains("fixture:lava_water"), "{error}");
    }
}
