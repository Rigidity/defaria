//! A [`MatcherDef`] from a script's value, for `block:is(matcher)` and
//! `world.item_is(item, matcher)`: the same shapes a mod file writes, as
//! Lua strings and tables. Ids name their mod in full (`"defaria:stone"`),
//! as everywhere in scripts.

use std::collections::BTreeMap;

use mlua::Value;

use crate::content::schema::{Condition, MatcherDef, MatcherMap, NotCondition, OneOrMany};

/// The matcher `value` writes: an id or `#tag`, a list of matchers, or a
/// table with `not`, or `block`/`item`, `when` and `materials`.
pub fn from_lua(value: Value) -> mlua::Result<MatcherDef> {
    match value {
        Value::String(text) => id(text.to_str()?.to_owned()).map(MatcherDef::Id),
        Value::Table(table) if table.raw_len() > 0 => {
            if table.pairs::<Value, Value>().count() != table.raw_len() {
                return Err(mlua::Error::runtime(
                    "a matcher is a list or a table of `block`, `when`, ..., not both",
                ));
            }
            table
                .sequence_values::<Value>()
                .map(|value| from_lua(value?))
                .collect::<mlua::Result<_>>()
                .map(MatcherDef::Any)
        }
        Value::Table(table) => {
            let mut map = MatcherMap::default();
            for pair in table.pairs::<String, Value>() {
                let (key, value) = pair?;
                match key.as_str() {
                    "block" => map.block = Some(from_lua(value)?),
                    "item" => map.item = Some(from_lua(value)?),
                    "not" => map.not = Some(from_lua(value)?),
                    "when" => map.when = when(value)?,
                    "materials" => map.materials = Some(strings(value)?),
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "a matcher has no `{key}`: it has `block` or `item`, `when`, \
                             `materials` or `not`"
                        )));
                    }
                }
            }
            MatcherDef::try_from(map).map_err(mlua::Error::runtime)
        }
        _ => Err(mlua::Error::runtime(
            "a matcher is an id or `#tag`, a list of matchers, or a table",
        )),
    }
}

/// An id, which must name its mod, or a `#tag`.
fn id(text: String) -> mlua::Result<String> {
    if text.starts_with('#') || text.contains(':') {
        Ok(text)
    } else {
        Err(mlua::Error::runtime(format!(
            "`{text}` needs its mod, as `mod:{text}`"
        )))
    }
}

/// A `when` table: each property's value, list of values, or `{ not }`.
fn when(value: Value) -> mlua::Result<BTreeMap<String, Condition>> {
    let Value::Table(table) = value else {
        return Err(mlua::Error::runtime("`when` is a table of properties"));
    };
    let mut out = BTreeMap::new();
    for pair in table.pairs::<String, Value>() {
        let (name, value) = pair?;
        let condition = match value {
            Value::Table(table) if table.raw_len() == 0 => {
                let not: Value = table.raw_get("not")?;
                Condition::Not(NotCondition { not: strings(not)? })
            }
            value => Condition::Is(strings(value)?),
        };
        out.insert(name, condition);
    }
    Ok(out)
}

/// A value or a list of them, as strings (booleans as `"true"` and
/// `"false"`, as block states give them).
fn strings(value: Value) -> mlua::Result<OneOrMany> {
    match value {
        Value::Table(table) => Ok(OneOrMany::Many(
            table
                .sequence_values::<Value>()
                .map(|value| one(value?))
                .collect::<mlua::Result<_>>()?,
        )),
        value => one(value).map(OneOrMany::One),
    }
}

fn one(value: Value) -> mlua::Result<String> {
    match value {
        Value::String(text) => Ok(text.to_str()?.to_owned()),
        Value::Boolean(value) => Ok(value.to_string()),
        Value::Integer(value) => Ok(value.to_string()),
        Value::Number(value) => Ok(value.to_string()),
        _ => Err(mlua::Error::runtime("a value is a string")),
    }
}
