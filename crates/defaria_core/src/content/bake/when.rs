//! `when` patterns: which states a variant, part or recipe applies to.

use std::collections::BTreeMap;

use crate::content::{Content, Property, schema::Condition};

/// A variant's `when`, worked out: for each property it names, which of
/// its values match.
pub(in crate::content) struct When(Vec<(usize, Vec<bool>)>);

/// Each of a list of `when`s worked out, an error naming the one at fault
/// by `label` and its place in the list ("variant 2: ...").
pub(in crate::content) fn all_whens<'d>(
    label: &str,
    list: impl Iterator<Item = &'d BTreeMap<String, Condition>>,
    properties: &[Property],
    namespace: &str,
    content: &Content,
) -> Result<Vec<When>, String> {
    list.enumerate()
        .map(|(i, when)| {
            When::new(when, properties, namespace, content)
                .map_err(|error| format!("{label} {}: {error}", i + 1))
        })
        .collect()
}

impl When {
    pub(in crate::content) fn new(
        when: &BTreeMap<String, Condition>,
        properties: &[Property],
        namespace: &str,
        content: &Content,
    ) -> Result<Self, String> {
        let mut out = Vec::new();
        for (name, condition) in when {
            let p = properties
                .iter()
                .position(|prop| &prop.name == name)
                .ok_or_else(|| format!("no property `{name}`"))?;
            let property = &properties[p];
            let (patterns, negate) = match condition {
                Condition::Is(values) => (values, false),
                Condition::Not(not) => (&not.not, true),
            };
            if patterns.values().is_empty() {
                return Err(format!("`{name}` lists no values"));
            }
            let mut matches = vec![false; property.values.len()];
            for pattern in patterns.values() {
                let hits = pattern_matches(property, pattern, namespace, content)?;
                if !hits.iter().any(|&hit| hit) {
                    return Err(format!("`{name}` has no value `{pattern}`"));
                }
                for (m, hit) in matches.iter_mut().zip(hits) {
                    *m |= hit;
                }
            }
            if negate {
                matches.iter_mut().for_each(|m| *m = !*m);
            }
            out.push((p, matches));
        }
        Ok(Self(out))
    }

    pub(in crate::content) fn matches(&self, index: &[usize]) -> bool {
        self.0.iter().all(|(p, values)| values[index[*p]])
    }
}

/// Which of a property's values `pattern` matches: a value, or for a
/// material property, `none`, a material or `#tag`, or for one of fluids,
/// a fluid or `#tag`.
pub(in crate::content) fn pattern_matches(
    property: &Property,
    pattern: &str,
    namespace: &str,
    content: &Content,
) -> Result<Vec<bool>, String> {
    if (property.materials || property.fluids)
        && let Some(tag) = pattern.strip_prefix('#')
    {
        let tagged = |value: &String| {
            if property.fluids {
                content
                    .fluids
                    .get(value)
                    .is_some_and(|fluid| fluid.has_tag(tag))
            } else {
                content.materials.get(value).is_some_and(|m| m.has_tag(tag))
            }
        };
        return Ok(property.values.iter().map(tagged).collect());
    }
    let value = property.qualified(pattern, namespace)?;
    Ok(property.values.iter().map(|v| *v == value).collect())
}

#[cfg(test)]
mod tests {
    use crate::content::{bake::test_util::*, test_mod};

    /// `when` can name materials directly (in this mod or not), list them,
    /// and mix them with tags under `not`.
    #[test]
    fn conditions_name_materials_by_id() {
        let content = materials(&[(
            "blocks/x.json5",
            r##"{
                properties: { ore: { materials: "#ore", optional: true } },
                model: "quad",
                textures: { all: "a" },
                variants: [
                    { when: { ore: "coal" }, name: "Coal" },
                    { when: { ore: ["test:iron", "none"] }, light: [1, 1, 1] },
                    { when: { ore: { not: ["coal", "#metal"] } }, name: "Plain" },
                ],
            }"##,
        )]);
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let block = content.block("test:x").unwrap();
        let state = |ore| content.state(block.state(&[("ore", ore)]).unwrap());
        assert_eq!(state("test:coal").name, "Coal");
        assert!(!state("test:coal").emits_light());
        assert!(state("test:iron").emits_light() && state("none").emits_light());
        assert_eq!(state("none").name, "Plain");
        assert_eq!(state("test:iron").name, "X");
    }

    /// An optional material adds `none` first; `when` matches it, `#tags`
    /// and `not`; and plain properties aren't part of the item.
    #[test]
    fn optional_materials_and_conditions_pick_variants() {
        let content = materials(&[(
            "blocks/stone.json5",
            r##"{
                name: "Stone",
                properties: {
                    ore: { materials: "#ore", optional: true },
                    rock: { materials: "#rock" },
                    lit: ["no", "yes"],
                },
                model: "quad",
                textures: { all: "a" },
                variants: [
                    {
                        when: { ore: { not: "none" } },
                        name: "{ore} Ore",
                        textures: { all: { texture: "ore", materials: { rock: "{rock}", ore: "{ore}" } } },
                    },
                    { when: { ore: "#metal" }, light: [5, 5, 5] },
                ],
            }"##,
        )]);
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let stone = content.block("test:stone").unwrap();
        assert_eq!(
            stone.properties[1].values,
            ["none", "test:coal", "test:iron"]
        );
        let state = |ore| content.state(stone.state(&[("ore", ore)]).unwrap());
        let (plain, coal, iron) = (state("none"), state("test:coal"), state("test:iron"));
        assert_eq!(plain.name, "Stone");
        assert_eq!(plain.faces[0].layer, content.texture("test:a").unwrap());
        assert_eq!(coal.name, "Coal Ore");
        assert_eq!(
            content.textures[coal.faces[0].layer as usize].id,
            "test:ore(ore=test:coal,rock=test:rock)"
        );
        assert!(!coal.emits_light() && iron.emits_light());
        // `lit` isn't part of the item: 3 ores × 1 rock.
        let item = content.item("test:stone").unwrap();
        assert_eq!(item.state_count, 3);
        let names: Vec<&str> = content
            .item_states
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["Stone", "Coal Ore", "Iron Ore"]);
    }

    /// A property of `fluids` lists those a tag has, by id, whichever file
    /// loads first, and `when` names them by id or tag.
    #[test]
    fn conditions_name_fluids() {
        const FLUID: &str = r##"fluid: { rate: 1, speed: 1, fall: 1, film: 0.25, ripple: 0.01,
            move_speed: 0.5, view: { color: "#1d3f73", distance: 14 } }"##;
        const GRAYS: &str = r##"{ palette: ["#111111", "#222222"], hardness: 1, weight: 1 }"##;
        let fluid =
            |tags: &str| format!(r#"{{ textures: {{ all: "a" }}, tags: [{tags}], {FLUID} }}"#);
        let (zinc, water, mist) = (fluid(r#""liquid", "hot""#), fluid(r#""liquid""#), fluid(""));
        let content = test_mod(&[
            ("blocks/zinc.json5", zinc.as_str()),
            ("blocks/water.json5", water.as_str()),
            ("blocks/mist.json5", mist.as_str()),
            ("materials/zinc.json5", GRAYS),
            ("materials/water.json5", GRAYS),
            (
                "blocks/jar.json5",
                r##"{
                    name: "Jar of {of}",
                    properties: {
                        of: { fluids: ["#liquid", "mist", "water"], default: "zinc" },
                    },
                    model: "quad",
                    textures: { all: "a" },
                    variants: [
                        { when: { of: "#hot" }, light: [5, 5, 5] },
                        { when: { of: ["water", "test:mist"] }, light: [1, 1, 1] },
                    ],
                }"##,
            ),
        ]);
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let jar = content.block("test:jar").unwrap();
        assert_eq!(
            jar.properties[0].values,
            ["test:zinc", "test:water", "test:mist"]
        );
        let states: Vec<_> = (jar.properties[0].values.iter())
            .map(|of| content.state(jar.state(&[("of", of)]).unwrap()))
            .map(|state| (state.name.as_str(), state.light[0]))
            .collect();
        assert_eq!(
            states,
            [("Jar of Zinc", 5), ("Jar of Water", 1), ("Jar of Mist", 1)]
        );
        // One item, whatever it holds.
        assert_eq!(content.item("test:jar").unwrap().state_count, 1);
    }

    /// A fluid a tag finds, but with no material to color it by, is left
    /// out and reported on its own file: it doesn't break another mod's
    /// tank.
    #[test]
    fn a_fluid_with_no_material_is_left_out() {
        let content = test_mod(&[
            (
                "blocks/acid.json5",
                r##"{ name: "Strong Acid", textures: { all: "a" }, tags: ["liquid"],
                     fluid: { rate: 1, speed: 1, fall: 1, film: 0.25, ripple: 0.01, move_speed: 0.5,
                              view: { color: "#1d3f73", distance: 14 } } }"##,
            ),
            (
                "blocks/water.json5",
                r##"{ name: "Fresh Water", textures: { all: "a" }, tags: ["liquid"],
                     fluid: { rate: 1, speed: 1, fall: 1, film: 0.25, ripple: 0.01, move_speed: 0.5,
                              view: { color: "#1d3f73", distance: 14 } } }"##,
            ),
            (
                "materials/water.json5",
                r##"{ palette: ["#111111", "#222222"], hardness: 1, weight: 1 }"##,
            ),
            (
                "blocks/jar.json5",
                r##"{ name: "Jar of {of}", properties: { of: { fluids: "#liquid" } }, model: "quad",
                     textures: { all: "a" }, machine: { tanks: { a: { capacity: 1, accepts: "#liquid" } } } }"##,
            ),
        ]);
        let [error] = &content.errors[..] else {
            panic!("one error: {}", errors(&content));
        };
        assert!(
            error.contains("acid.json5") && error.contains("no material `test:acid`"),
            "{error}"
        );
        let jar = content.block("test:jar").unwrap();
        assert_eq!(jar.properties[0].values, ["test:water"]);
        assert_eq!(
            content.state(jar.default_state()).name,
            "Jar of Fresh Water"
        );
        // It's taken all the same.
        let machine = content.machine(jar.default_state()).unwrap();
        assert_eq!(machine.tanks[0].accepts, ["test:acid", "test:water"]);
    }

    /// Mistakes in a property of `fluids` say what's wrong.
    #[test]
    fn bad_fluid_properties_are_errors() {
        for (property, error) in [
            (r##"{ fluids: "#liquid" }"##, "no fluid has tag `liquid`"),
            (r#"{ fluids: "x" }"#, "`test:x` isn't a fluid"),
            (r#"{ fluids: [] }"#, "it lists no fluids"),
            (r#"{ fluids: "x", values: ["a"] }"#, "give one of"),
            (
                r#"{ fluids: "x", optional: true }"#,
                "don't go with `fluids`",
            ),
            (r#"{ fluids: "x", item: true }"#, "don't go with `fluids`"),
        ] {
            let block = format!(
                r#"{{ properties: {{ of: {property} }}, model: "quad", textures: {{ all: "a" }} }}"#
            );
            let content = test_mod(&[("blocks/x.json5", block.as_str())]);
            assert!(
                errors(&content).contains(error),
                "{property}: {}",
                errors(&content)
            );
        }
    }
}
