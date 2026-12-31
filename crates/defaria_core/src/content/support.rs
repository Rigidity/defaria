//! A block's `support`: what it must rest on, and on which side. A plant
//! stands on the blocks its `support` lists, under it; a block hung on a
//! wall can rest on any solid face, on the side a property says. Worked out once every block
//! is in, as it names other blocks, into a [`Support`] on the block
//! ([`Block::support`](super::Block::support)).

use super::{
    BlockState, Content, Direction, index_of,
    matcher::block_states,
    schema::{MatcherDef, SupportsDef},
};

/// What a block must rest on: which side, and what holds it there.
#[derive(Debug, Clone, PartialEq)]
pub struct Support {
    pub side: SupportSide,
    pub by: SupportBy,
}

/// The side a block rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SupportSide {
    /// Always the same side (a plant's is down).
    Fixed(Direction),
    /// The value of the block's property at this index into its
    /// properties, whose values are all direction names (a wire's `on`).
    Property(usize),
}

/// What holds a block up on the side it rests on.
#[derive(Debug, Clone, PartialEq)]
pub enum SupportBy {
    /// These states, sorted.
    States(Vec<BlockState>),
    /// Any state but these, sorted: a `{ not }` matcher's, kept as what it
    /// doesn't match, so it's small and covers blocks added later (the
    /// halves of a double slab).
    NotStates(Vec<BlockState>),
    /// Any block whose face toward it is solid: covers that side.
    Solid,
}

/// Works out the `support` of the block at `index` in
/// [`Content::blocks`] and keeps it on the block. An error leaves the
/// block without one.
pub(super) fn bake(
    index: usize,
    def: &SupportsDef,
    namespace: &str,
    content: &mut Content,
) -> Result<(), String> {
    let (side, blocks, solid) = match def {
        SupportsDef::Blocks(blocks) => (None, Some(blocks), false),
        SupportsDef::Rule(rule) => (rule.side.as_deref(), rule.blocks.as_ref(), rule.solid),
    };
    let side = match side {
        None => SupportSide::Fixed(Direction::Down),
        Some(side) => parse_side(side, index, content)?,
    };
    let by = match (blocks, solid) {
        (None, false) => return Err("`support` names no blocks".into()),
        (Some(_), true) => return Err("`support` names blocks and says `solid`: give one".into()),
        (None, true) => SupportBy::Solid,
        (Some(MatcherDef::Not(not)), false) => SupportBy::NotStates(
            block_states(not, namespace, content).map_err(|error| format!("`support`: {error}"))?,
        ),
        (Some(blocks), false) => SupportBy::States(
            block_states(blocks, namespace, content)
                .map_err(|error| format!("`support`: {error}"))?,
        ),
    };
    // Each state's side, worked out once.
    let block = &content.blocks[index];
    let first = block.first_state as usize;
    let sides: Vec<_> = (0..block.state_count as usize)
        .map(|offset| match side {
            SupportSide::Fixed(side) => Some(side),
            SupportSide::Property(at) => {
                let value = &block.properties[at].values[index_of(&block.properties, offset)[at]];
                Direction::from_name(value)
            }
        })
        .collect();
    for (offset, side) in sides.into_iter().enumerate() {
        content.states[first + offset].rests_on = side;
    }
    content.blocks[index].support = Some(Support { side, by });
    Ok(())
}

/// A `support`'s `side`: a direction, or `{property}` naming one of the
/// block's properties whose values are all directions.
fn parse_side(side: &str, index: usize, content: &Content) -> Result<SupportSide, String> {
    if let Some(name) = side.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        let properties = &content.blocks[index].properties;
        let at = properties
            .iter()
            .position(|p| p.name == name)
            .ok_or_else(|| format!("`support` side: no property `{name}`"))?;
        if let Some(value) = properties[at]
            .values
            .iter()
            .find(|v| Direction::from_name(v).is_none())
        {
            return Err(format!(
                "`support` side: `{name}` has `{value}`, which isn't a direction"
            ));
        }
        return Ok(SupportSide::Property(at));
    }
    Direction::from_name(side)
        .map(SupportSide::Fixed)
        .ok_or_else(|| format!("`support` side `{side}` isn't a direction or a `{{property}}`"))
}

impl Content {
    /// The side `block` rests on, if its block has a `support`: what's
    /// there must hold it up ([`Content::supports`]).
    pub fn support_side(&self, block: BlockState) -> Option<Direction> {
        self.state(block).rests_on
    }

    /// Whether `block` can rest on `on`, the block on the side it rests on
    /// ([`Content::support_side`]): always, unless its block has a
    /// `support`, which must list `on`, or, for a solid one, `on` must
    /// cover its face toward `block`.
    pub fn supports(&self, block: BlockState, on: BlockState) -> bool {
        let Some(support) = &self.block_of(block).support else {
            return true;
        };
        // Removing a disposable mark must never take a dependent block
        // with it, even when a matcher names the mark explicitly.
        if self.state(on).surface_detail {
            return false;
        }
        match &support.by {
            SupportBy::States(states) => states.binary_search(&on).is_ok(),
            SupportBy::NotStates(states) => states.binary_search(&on).is_err(),
            SupportBy::Solid => self
                .support_side(block)
                .is_some_and(|side| self.state(on).occludes(side.opposite())),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::content::{Direction, block, block_with, fixture, test_mod};

    /// `support` is any matcher: an id, a `#tag`, one object, `{ not }`;
    /// or a rule with `blocks`, whose `side` defaults to down.
    #[test]
    fn support_takes_any_matcher() {
        for (support, on_rock, on_ground) in [
            (r#""rock""#, true, false),
            (r##""#hard""##, true, false),
            (r#"{ block: "ground", when: { wet: "true" } }"#, false, true),
            (r#"{ not: "rock" }"#, false, true),
            (r#"{ blocks: ["rock", "ground"] }"#, true, true),
        ] {
            let content = test_mod(&[
                (
                    "blocks/ground.json5",
                    r#"{ properties: { wet: ["true"] }, model: "quad", textures: { all: "a" } }"#,
                ),
                (
                    "blocks/rock.json5",
                    r#"{ model: "quad", textures: { all: "a" }, tags: ["hard"] }"#,
                ),
                (
                    "blocks/reed.json5",
                    &format!(
                        r#"{{ model: "quad", textures: {{ all: "a" }}, support: {support} }}"#
                    ),
                ),
            ]);
            assert!(content.errors.is_empty(), "{support}: {:?}", content.errors);
            let reed = content.default_state("test:reed").unwrap();
            let rock = content.default_state("test:rock").unwrap();
            let ground = content.default_state("test:ground").unwrap();
            assert_eq!(
                content.support_side(reed),
                Some(Direction::Down),
                "{support}"
            );
            assert_eq!(content.supports(reed, rock), on_rock, "{support} on rock");
            assert_eq!(
                content.supports(reed, ground),
                on_ground,
                "{support} on ground"
            );
        }
    }

    #[test]
    fn plants_stand_on_what_their_support_lists() {
        let content = fixture();
        let tuft = block("tuft");
        let grass = crate::content::grass();
        let dirt = block_with("soil", &[("soil", "fixture:dirt"), ("turf", "none")]);
        assert!(content.support_side(tuft).is_some());
        assert!(content.supports(tuft, grass));
        assert!(content.supports(tuft, dirt));
        // Bare loam is soil plants grow in, like bare dirt; bare sand isn't.
        let loam = block_with("soil", &[("soil", "fixture:loam"), ("turf", "none")]);
        for plant in ["tuft", "tulip", "daisy", "bluebell", "fern", "mushroom"] {
            assert!(content.supports(block(plant), loam), "{plant} on loam");
        }
        assert!(!content.supports(block("dead_bush"), loam));
        assert!(!content.supports(tuft, crate::content::sand()));
        assert!(!content.supports(tuft, block("stone")));
        assert!(!content.supports(tuft, crate::content::BlockState::AIR));
        assert!(!content.supports(tuft, tuft));
        // Grass on sand holds grass plants, and not a dead bush, which
        // wants bare sand.
        let grassy_sand = block_with(
            "soil",
            &[("soil", "fixture:sand"), ("turf", "fixture:grass")],
        );
        let bush = block("dead_bush");
        assert!(content.supports(tuft, grassy_sand));
        assert!(content.supports(bush, crate::content::sand()));
        assert!(!content.supports(bush, grassy_sand));
        assert!(!content.supports(bush, grass));
        // Blocks without a `support` stand on anything, air included.
        assert!(content.support_side(block("stone")).is_none());
        assert!(content.supports(block("stone"), crate::content::BlockState::AIR));
    }

    #[test]
    fn support_matches_states_by_when() {
        let content = test_mod(&[
            (
                "blocks/ground.json5",
                r#"{ properties: { wet: ["false", "true"] }, model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "blocks/rock.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "blocks/reed.json5",
                r#"{ model: "quad", textures: { all: "a" },
                     support: [{ block: "ground", when: { wet: "true" } }, { block: "rock" }] }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let reed = content.default_state("test:reed").unwrap();
        let wet = content
            .block_state("test:ground", &[("wet", "true")])
            .unwrap();
        let dry = content
            .block_state("test:ground", &[("wet", "false")])
            .unwrap();
        let rock = content.default_state("test:rock").unwrap();
        assert!(content.supports(reed, wet));
        assert!(content.supports(reed, rock));
        assert!(!content.supports(reed, dry));
    }

    /// A rule rests a block on any block covering its face toward it, on
    /// the side its property says, or on the blocks it lists on a fixed
    /// side.
    #[test]
    fn rules_rest_blocks_on_a_side() {
        use crate::content::{BlockState, Direction};
        let content = test_mod(&[
            // A quad covers only its top.
            (
                "blocks/floor.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "blocks/lamp.json5",
                r#"{ model: "quad", textures: { all: "a" },
                     properties: { on: ["down", "up", "north", "south", "east", "west"] },
                     support: { side: "{on}", solid: true } }"#,
            ),
            (
                "blocks/vine.json5",
                r#"{ model: "quad", textures: { all: "a" },
                     support: { side: "north", blocks: [{ block: "floor" }] } }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let lamp = |on: &str| content.block_state("test:lamp", &[("on", on)]).unwrap();
        let floor = content.default_state("test:floor").unwrap();
        let vine = content.default_state("test:vine").unwrap();
        assert_eq!(content.support_side(lamp("down")), Some(Direction::Down));
        assert_eq!(content.support_side(lamp("east")), Some(Direction::East));
        assert!(content.support_side(lamp("up")).is_some());
        // The floor covers its top: a lamp on it stands, one under it
        // doesn't hang.
        assert!(content.supports(lamp("down"), floor));
        assert!(!content.supports(lamp("up"), floor));
        assert!(!content.supports(lamp("down"), BlockState::AIR));
        assert_eq!(content.support_side(vine), Some(Direction::North));
        assert!(content.supports(vine, floor));
        assert!(!content.supports(vine, lamp("down")));
        assert_eq!(content.support_side(floor), None);
    }

    /// A wire rests on any solid face on the side its `on` says, and only
    /// there.
    #[test]
    fn wires_rest_on_solid_faces_on_their_side() {
        let content = fixture();
        let wire = |on: &str| content.block_state("fixture:wire", &[("on", on)]).unwrap();
        let stone = block("stone");
        let air = crate::content::BlockState::AIR;
        assert_eq!(
            content.support_side(wire("down")),
            Some(crate::content::Direction::Down)
        );
        assert_eq!(
            content.support_side(wire("north")),
            Some(crate::content::Direction::North)
        );
        assert!(content.support_side(wire("north")).is_some());
        assert!(content.supports(wire("north"), stone));
        assert!(content.supports(wire("down"), block("soil")), "soil");
        assert!(content.supports(wire("up"), block("planks")));
        assert!(!content.supports(wire("north"), air));
        assert!(!content.supports(wire("down"), wire("up")));
        assert!(!content.supports(wire("down"), content.default_state("fixture:pipe").unwrap()));
        // A slab holds a wire on its full bottom face, not on its top.
        let slab = block("slab(stone)");
        assert!(content.supports(wire("up"), slab));
        assert!(!content.supports(wire("down"), slab));
        // Plants still stand on the blocks they list, under them.
        assert_eq!(
            content.support_side(block("tuft")),
            Some(crate::content::Direction::Down)
        );
        assert_eq!(content.support_side(stone), None);
    }

    #[test]
    fn bad_support_is_reported() {
        for (support, error) in [
            ("[]", "an empty list matches nothing"),
            ("{ side: \"up\" }", "names no blocks"),
            (
                "{ solid: true, blocks: [{ block: \"stone\" }] }",
                "give one",
            ),
            ("{ side: \"sideways\", solid: true }", "isn't a direction"),
            (
                "{ side: \"{facing}\", solid: true }",
                "no property `facing`",
            ),
            (r#"[{ block: "nothing" }]"#, "no block `test:nothing`"),
            (
                r#"[{ block: "rock", when: { wet: "true" } }]"#,
                "no property `wet`",
            ),
            (
                r#"{ side: "down", block: "rock" }"#,
                "names its blocks in `blocks`",
            ),
            (r#"{ item: "rock" }"#, "names them with `block`, not `item`"),
        ] {
            let content = test_mod(&[
                (
                    "blocks/rock.json5",
                    r#"{ model: "quad", textures: { all: "a" } }"#,
                ),
                (
                    "blocks/reed.json5",
                    &format!(
                        r#"{{ model: "quad", textures: {{ all: "a" }}, support: {support} }}"#
                    ),
                ),
            ]);
            assert!(
                content
                    .errors
                    .iter()
                    .any(|e| e.contains("reed") && e.contains(error)),
                "{support}: {:?}",
                content.errors
            );
        }
    }
}
