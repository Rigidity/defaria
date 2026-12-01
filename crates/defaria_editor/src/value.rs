//! A file's contents as the editor holds them: JSON values whose objects
//! keep their keys in the order the file has them, so saving doesn't
//! shuffle a file (`serde_json`'s objects sort their keys).

use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

/// A JSON value with ordered objects.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

/// A number, kept as an integer when it was written as one, so `3` stays
/// `3` and not `3.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    pub fn as_f64(self) -> f64 {
        match self {
            Number::Int(n) => n as f64,
            Number::Float(n) => n,
        }
    }
}

/// One step of a path into a value: an object's key or an array's index.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    Key(String),
    Index(usize),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Step::Key(key) => write!(f, ".{key}"),
            Step::Index(index) => write!(f, "[{index}]"),
        }
    }
}

/// A path's steps as text: `.layers[0].image`.
pub fn path_text(path: &[Step]) -> String {
    path.iter().map(Step::to_string).collect()
}

/// Reads a path as text (`.layers[0].image`, `layers.0.image` or
/// `/layers/0/image`), as headless scripts write them. Steps that are all
/// digits are indices.
pub fn parse_path(text: &str) -> Vec<Step> {
    text.split(['.', '/', '[', ']'])
        .filter(|step| !step.is_empty())
        .map(|step| match step.parse() {
            Ok(index) => Step::Index(index),
            Err(_) => Step::Key(step.to_string()),
        })
        .collect()
}

impl Json {
    /// An empty object.
    pub fn object() -> Json {
        Json::Object(Vec::new())
    }

    /// Reads JSON5 text.
    pub fn parse(text: &str) -> Result<Json, String> {
        defaria_core::content::load::check_nesting(text)?;
        json5::from_str(text).map_err(|error| error.to_string())
    }

    /// The value at `key`, if this is an object that has it.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(text) => Some(text),
            _ => None,
        }
    }

    /// The value at `path`.
    pub fn at(&self, path: &[Step]) -> Option<&Json> {
        path.iter()
            .try_fold(self, |value, step| match (value, step) {
                (Json::Object(_), Step::Key(key)) => value.get(key),
                (Json::Array(items), Step::Index(index)) => items.get(*index),
                _ => None,
            })
    }

    /// The value at `path`, to change.
    pub fn at_mut(&mut self, path: &[Step]) -> Option<&mut Json> {
        path.iter()
            .try_fold(self, |value, step| match (value, step) {
                (Json::Object(members), Step::Key(key)) => {
                    members.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
                }
                (Json::Array(items), Step::Index(index)) => items.get_mut(*index),
                _ => None,
            })
    }

    /// Sets the value at `path`, adding the key at its end if the object
    /// lacks it, and making objects on the way. An index may be one past an
    /// array's end, which appends.
    pub fn set(&mut self, path: &[Step], new: Json) -> Result<(), String> {
        let Some((last, parent)) = path.split_last() else {
            *self = new;
            return Ok(());
        };
        let mut value = self;
        for step in parent {
            value = match (value, step) {
                (Json::Object(members), Step::Key(key)) => {
                    match members.iter().position(|(k, _)| k == key) {
                        Some(i) => &mut members[i].1,
                        None => {
                            members.push((key.clone(), Json::object()));
                            &mut members.last_mut().unwrap().1
                        }
                    }
                }
                (Json::Array(items), Step::Index(index)) if *index < items.len() => {
                    &mut items[*index]
                }
                (_, step) => return Err(format!("nothing at {step}")),
            };
        }
        match (value, last) {
            (Json::Object(members), Step::Key(key)) => {
                match members.iter_mut().find(|(k, _)| k == key) {
                    Some((_, old)) => *old = new,
                    None => members.push((key.clone(), new)),
                }
                Ok(())
            }
            (Json::Array(items), Step::Index(index)) if *index < items.len() => {
                items[*index] = new;
                Ok(())
            }
            (Json::Array(items), Step::Index(index)) if *index == items.len() => {
                items.push(new);
                Ok(())
            }
            (_, step) => Err(format!("nothing at {step}")),
        }
    }

    /// Removes the value at `path` (an object's key, or an array's item),
    /// returning it.
    pub fn remove(&mut self, path: &[Step]) -> Option<Json> {
        let (last, parent) = path.split_last()?;
        match (self.at_mut(parent)?, last) {
            (Json::Object(members), Step::Key(key)) => {
                let i = members.iter().position(|(k, _)| k == key)?;
                Some(members.remove(i).1)
            }
            (Json::Array(items), Step::Index(index)) if *index < items.len() => {
                Some(items.remove(*index))
            }
            _ => None,
        }
    }

    /// Renames the key at `path`, keeping its place. Fails if the object
    /// already has `new`.
    pub fn rename(&mut self, path: &[Step], new: &str) -> Result<(), String> {
        let Some((Step::Key(old), parent)) = path.split_last() else {
            return Err("only an object's keys can be renamed".into());
        };
        let Some(Json::Object(members)) = self.at_mut(parent) else {
            return Err("not in an object".into());
        };
        if old != new && members.iter().any(|(k, _)| k == new) {
            return Err(format!("`{new}` is already there"));
        }
        let member = members
            .iter_mut()
            .find(|(k, _)| k == old)
            .ok_or_else(|| format!("no `{old}`"))?;
        member.0 = new.to_string();
        Ok(())
    }

    /// As a `serde_json` value (whose objects sort their keys), for
    /// checking it against a schema.
    pub fn to_serde(&self) -> serde_json::Value {
        match self {
            Json::Null => serde_json::Value::Null,
            Json::Bool(b) => (*b).into(),
            Json::Number(Number::Int(n)) => (*n).into(),
            Json::Number(Number::Float(n)) => serde_json::Number::from_f64(*n)
                .map_or(serde_json::Value::Null, serde_json::Value::Number),
            Json::String(text) => text.clone().into(),
            Json::Array(items) => items.iter().map(Json::to_serde).collect(),
            Json::Object(members) => serde_json::Value::Object(
                members
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_serde()))
                    .collect(),
            ),
        }
    }

    /// From a `serde_json` value, such as a schema's default.
    pub fn from_serde(value: &serde_json::Value) -> Json {
        match value {
            serde_json::Value::Null => Json::Null,
            serde_json::Value::Bool(b) => Json::Bool(*b),
            serde_json::Value::Number(n) => Json::Number(match n.as_i64() {
                Some(n) => Number::Int(n),
                None => Number::Float(n.as_f64().unwrap_or(0.0)),
            }),
            serde_json::Value::String(text) => Json::String(text.clone()),
            serde_json::Value::Array(items) => {
                Json::Array(items.iter().map(Json::from_serde).collect())
            }
            serde_json::Value::Object(members) => Json::Object(
                members
                    .iter()
                    .map(|(k, v)| (k.clone(), Json::from_serde(v)))
                    .collect(),
            ),
        }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON5 value")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Json, E> {
        Ok(Json::Bool(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Json, E> {
        Ok(Json::Number(Number::Int(value)))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Json, E> {
        Ok(Json::Number(match i64::try_from(value) {
            Ok(n) => Number::Int(n),
            Err(_) => Number::Float(value as f64),
        }))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Json, E> {
        Ok(Json::Number(Number::Float(value)))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Json, E> {
        Ok(Json::String(value.to_string()))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Json, E> {
        Ok(Json::String(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Json::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut members: Vec<(String, Json)> = Vec::new();
        while let Some((key, value)) = map.next_entry::<String, Json>()? {
            // A repeated key: the last one wins, as serde reads it.
            members.retain(|(k, _)| *k != key);
            members.push((key, value));
        }
        Ok(Json::Object(members))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_keep_their_order() {
        let value = Json::parse("{ zeta: 1, alpha: 2.5, mid: [true, null, 'x'] }").unwrap();
        let Json::Object(members) = &value else {
            panic!("{value:?}")
        };
        let keys: Vec<&str> = members.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["zeta", "alpha", "mid"]);
        assert_eq!(value.get("zeta"), Some(&Json::Number(Number::Int(1))));
        assert_eq!(value.get("alpha"), Some(&Json::Number(Number::Float(2.5))));
    }

    #[test]
    fn paths_set_remove_and_rename() {
        let mut value = Json::parse("{ layers: [{ image: 'a' }] }").unwrap();
        let image = parse_path(".layers[0].image");
        assert_eq!(value.at(&image), Some(&Json::String("a".into())));
        value.set(&image, Json::String("b".into())).unwrap();
        value
            .set(&parse_path("layers.1"), Json::String("c".into()))
            .unwrap();
        value
            .set(&parse_path("/sky/day"), Json::Number(Number::Int(3)))
            .unwrap();
        assert_eq!(
            value,
            Json::parse("{ layers: [{ image: 'b' }, 'c'], sky: { day: 3 } }").unwrap()
        );
        assert!(value.set(&parse_path("layers.5"), Json::Null).is_err());
        assert_eq!(
            value.remove(&parse_path("layers.1")),
            Some(Json::String("c".into()))
        );
        value.rename(&parse_path("sky"), "heaven").unwrap();
        assert_eq!(
            value,
            Json::parse("{ layers: [{ image: 'b' }], heaven: { day: 3 } }").unwrap()
        );
        assert!(value.rename(&parse_path("heaven"), "layers").is_err());
        // Renamed to its own name: nothing changes.
        value.rename(&parse_path("heaven"), "heaven").unwrap();
        assert_eq!(
            value.remove(&parse_path("heaven")),
            Some(Json::parse("{ day: 3 }").unwrap())
        );
        assert_eq!(value.at(&parse_path("heaven")), None);
        // A key written twice is the last of them, once.
        assert_eq!(
            Json::parse("{ a: 1, a: 2 }").unwrap(),
            Json::parse("{ a: 2 }").unwrap()
        );
        assert_eq!(
            path_text(&parse_path("layers[0].image")),
            ".layers[0].image"
        );
    }
}
