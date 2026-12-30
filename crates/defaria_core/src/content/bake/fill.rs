//! Filling `{property}` in references and names, and the other names the
//! bake makes up.

use crate::content::{Content, NONE, Property};

/// Fills `{property}` in `text` with whatever `value` gives for it.
fn fill_with(text: &str, mut value: impl FnMut(&str) -> Option<String>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find('}')
            .ok_or_else(|| format!("`{text}` has a `{{` with no `}}`"))?;
        let name = &rest[start + 1..start + end];
        let filled = value(name)
            .ok_or_else(|| format!("`{text}` uses `{{{name}}}`, which isn't a property"))?;
        out.push_str(&filled);
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The properties `text` fills in (`{head} Pickaxe`: `head`), each once.
pub(super) fn template_props(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}') else {
            break;
        };
        let name = rest[start + 1..start + end].to_string();
        if !names.contains(&name) {
            names.push(name);
        }
        rest = &rest[start + end + 1..];
    }
    names
}

/// Fills `{property}` in a description as in a name, keeping the lines
/// it's written in.
pub(super) fn fill_description(
    text: &str,
    properties: &[Property],
    index: &[usize],
    content: &Content,
) -> Result<String, String> {
    (text.lines())
        .map(|line| fill_display(line, properties, index, content, true))
        .collect::<Result<Vec<_>, _>>()
        .map(|lines| lines.join("\n"))
        .map_err(|error| {
            let error = error.replace("isn't a property", "isn't a property the item has");
            format!("`description`: {error}")
        })
}

/// Fills `{property}` in a reference with the state's value of that
/// property: for a material, its id.
pub(super) fn fill(text: &str, values: &[(String, String)]) -> Result<String, String> {
    fill_with(text, |name| {
        values
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    })
}

/// Fills `{property}` in a name: a material's or fluid's name, nothing for
/// `none`, or the plain value. Spaces left doubled or at the ends by an
/// empty value are taken out.
pub(super) fn fill_name(
    text: &str,
    properties: &[Property],
    index: &[usize],
    content: &Content,
) -> Result<String, String> {
    fill_display(text, properties, index, content, false)
}

fn fill_display(
    text: &str,
    properties: &[Property],
    index: &[usize],
    content: &Content,
    descriptions: bool,
) -> Result<String, String> {
    let name = fill_with(text, |name| {
        if descriptions && let Some(key) = name.strip_suffix(".description") {
            let p = properties
                .iter()
                .position(|prop| prop.name == key && prop.materials)?;
            let id = &properties[p].values[index[p]];
            return Some(
                content
                    .materials
                    .get(id)
                    .and_then(|m| m.description.clone())
                    .unwrap_or_default(),
            );
        }
        let p = properties.iter().position(|prop| prop.name == name)?;
        let value = &properties[p].values[index[p]];
        Some(if properties[p].fluids {
            content.fluids[value].name.clone()
        } else if !properties[p].materials {
            value.clone()
        } else if value == NONE {
            String::new()
        } else {
            content.materials[value].name.clone()
        })
    })?;
    Ok(name.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The last part of an id (after `:` or `/`), in title case with spaces
/// for underscores: `defaria:hot_oil` is "Hot oil".
pub fn title_case(id: &str) -> String {
    let name = id.rsplit(['/', ':']).next().unwrap_or(id).replace('_', " ");
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// `noun`, in lower case, after `a` or `an`: "an axe".
pub fn with_article(noun: &str) -> String {
    let vowel = noun.starts_with(['a', 'e', 'i', 'o', 'u']);
    format!("{} {noun}", if vowel { "an" } else { "a" })
}

/// Names the state an error is about, if the block has properties.
pub(in crate::content) fn in_state(values: &[(String, String)], error: String) -> String {
    if values.is_empty() {
        return error;
    }
    let state: Vec<String> = values.iter().map(|(n, v)| format!("{n}={v}")).collect();
    format!("state {}: {error}", state.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::bake::test_util::*;

    #[test]
    fn fill_replaces_property_names() {
        let values = [("color".to_string(), "red".to_string())];
        assert_eq!(fill("wool_{color}", &values).unwrap(), "wool_red");
        assert_eq!(fill("plain", &values).unwrap(), "plain");
        assert!(fill("wool_{colour}", &values).is_err());
        assert!(fill("wool_{color", &values).is_err());
    }

    #[test]
    fn names_skip_empty_values() {
        let content = materials(&[(
            "blocks/x.json5",
            r##"{ name: "{ore} Rock", properties: { ore: { materials: "#ore", optional: true } },
                 model: "quad", textures: { all: "a" } }"##,
        )]);
        let block = content.block("test:x").unwrap();
        assert_eq!(content.state(block.default_state()).name, "Rock");
    }

    #[test]
    fn nouns_take_their_article() {
        assert_eq!(with_article("gravestone"), "a gravestone");
        assert_eq!(with_article("axe"), "an axe");
    }

    #[test]
    fn names_default_to_the_id_in_title_case() {
        assert_eq!(title_case("fixture:grass_top"), "Grass top");
        assert_eq!(title_case("fixture:ores/iron_ore"), "Iron ore");
    }
}
