//! Reading the mod formats' JSON Schemas (`DefKind::schema`) as the
//! shapes the editor's forms are built from.

use serde_json::{Map, Value};

use crate::value::{Json, Number};

/// A schema node within its root document (whose `$defs` its `$ref`s
/// point into).
#[derive(Clone, Copy)]
pub struct Node<'a> {
    pub root: &'a Value,
    pub value: &'a Value,
}

/// What a schema node asks for, as the form shows it.
pub enum Shape<'a> {
    /// Anything: edited as JSON5 text.
    Any,
    Bool,
    Integer {
        min: Option<f64>,
        max: Option<f64>,
    },
    Number {
        min: Option<f64>,
        max: Option<f64>,
    },
    String,
    /// One of a list of strings, each with what it means.
    Choice(Vec<(String, Option<&'a str>)>),
    /// Exactly this value.
    Const(&'a Value),
    /// An object with named fields.
    Struct {
        properties: &'a Map<String, Value>,
        required: Vec<&'a str>,
    },
    /// An object whose keys are names the file picks, every value of one
    /// kind.
    Map(Node<'a>),
    List {
        items: Node<'a>,
        min: Option<usize>,
        max: Option<usize>,
    },
    /// Any one of these forms.
    Variants(Vec<Node<'a>>),
}

impl<'a> Node<'a> {
    pub fn root(root: &'a Value) -> Node<'a> {
        Node { root, value: root }
    }

    pub(crate) fn with(self, value: &'a Value) -> Node<'a> {
        Node {
            root: self.root,
            value,
        }
    }

    fn get(self, key: &str) -> Option<&'a Value> {
        self.value.get(key)
    }

    /// Whether it's the type `name` of the `$defs`, or that or `null`.
    pub fn is_def(self, name: &str) -> bool {
        let names = |node: Node| {
            node.get("$ref")
                .and_then(Value::as_str)
                .is_some_and(|target| target.strip_prefix("#/$defs/") == Some(name))
        };
        names(self) || self.forms().into_iter().any(names)
    }

    /// The node its `$ref` points to (followed to the end), or itself.
    pub fn resolve(self) -> Node<'a> {
        let mut node = self;
        for _ in 0..32 {
            let Some(target) = node.get("$ref").and_then(Value::as_str) else {
                break;
            };
            let Some(name) = target.strip_prefix("#/$defs/") else {
                break;
            };
            match self.root.get("$defs").and_then(|defs| defs.get(name)) {
                Some(def) => node = node.with(def),
                None => break,
            }
        }
        node
    }

    /// What kind of definition the strings in it name, if it says
    /// (`x-ref`, on the field or the type it refers to).
    /// What a map's keys name, if they're references (`x-ref-keys`).
    pub fn x_ref_keys(self) -> Option<&'a str> {
        self.get("x-ref-keys")
            .or_else(|| self.resolve().get("x-ref-keys"))
            .and_then(Value::as_str)
    }

    pub fn x_ref(self) -> Option<&'a str> {
        self.get("x-ref")
            .or_else(|| self.resolve().get("x-ref"))
            .and_then(Value::as_str)
    }

    /// The schema of field `name`, if it's an object with one.
    pub fn field(self, name: &str) -> Option<Node<'a>> {
        match self.shape() {
            Shape::Struct { properties, .. } => {
                properties.get(name).map(|field| self.resolve().with(field))
            }
            _ => None,
        }
    }

    /// The name of the type it's a `$ref` to, if it is one.
    pub fn ref_name(self) -> Option<&'a str> {
        self.get("$ref")?.as_str()?.strip_prefix("#/$defs/")
    }

    /// What it says it is, its own or what it refers to.
    pub fn description(self) -> Option<&'a str> {
        self.get("description")
            .or_else(|| self.resolve().get("description"))
            .and_then(Value::as_str)
    }

    /// Its default, if it says one that isn't `null`.
    pub fn default_value(self) -> Option<&'a Value> {
        self.get("default").filter(|value| !value.is_null())
    }

    /// Whether `null` is one of its forms (a field that can be left out).
    pub fn nullable(self) -> bool {
        let node = self.resolve();
        let null_type = match node.get("type") {
            Some(Value::String(t)) => t == "null",
            Some(Value::Array(types)) => types.iter().any(|t| t == "null"),
            _ => false,
        };
        null_type || node.forms().iter().any(|form| form.nullable())
    }

    /// Its `anyOf` or `oneOf` forms.
    fn forms(self) -> Vec<Node<'a>> {
        self.get("anyOf")
            .or_else(|| self.get("oneOf"))
            .and_then(Value::as_array)
            .map(|forms| forms.iter().map(|form| self.with(form)).collect())
            .unwrap_or_default()
    }

    /// Its forms but `null`.
    fn non_null_forms(self) -> Vec<Node<'a>> {
        self.forms()
            .into_iter()
            .filter(|form| form.resolve().get("type").and_then(Value::as_str) != Some("null"))
            .collect()
    }

    /// What it asks for.
    pub fn shape(self) -> Shape<'a> {
        let node = self.resolve();
        if let Some(value) = node.get("const") {
            return Shape::Const(value);
        }
        if let Some(choices) = node.choices() {
            return Shape::Choice(choices);
        }
        let forms = node.non_null_forms();
        if !forms.is_empty() {
            return match <[Node; 1]>::try_from(forms) {
                Ok([form]) => form.shape(),
                Err(forms) => Shape::Variants(forms),
            };
        }
        let number = |key| node.get(key).and_then(Value::as_f64);
        match node.base_type() {
            Some("boolean") => Shape::Bool,
            Some("integer") => {
                // Only the smaller types' limits are written out.
                let (least, most) = match node.get("format").and_then(Value::as_str) {
                    Some("uint32") => (Some(0.0), Some(u32::MAX.into())),
                    Some("int32") => (Some(i32::MIN.into()), Some(i32::MAX.into())),
                    _ => (None, None),
                };
                Shape::Integer {
                    min: number("minimum").or(least),
                    max: number("maximum").or(most),
                }
            }
            Some("number") => Shape::Number {
                min: number("minimum"),
                max: number("maximum"),
            },
            Some("string") => Shape::String,
            Some("array") => {
                let count = |key| node.get(key).and_then(Value::as_u64).map(|n| n as usize);
                Shape::List {
                    items: node.with(node.get("items").unwrap_or(&Value::Bool(true))),
                    min: count("minItems"),
                    max: count("maxItems"),
                }
            }
            Some("object") => match (node.get("properties"), node.get("additionalProperties")) {
                (Some(Value::Object(properties)), _) => Shape::Struct {
                    properties,
                    required: node
                        .get("required")
                        .and_then(Value::as_array)
                        .map(|names| names.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default(),
                },
                (_, Some(values @ Value::Object(_))) => Shape::Map(node.with(values)),
                _ => Shape::Any,
            },
            _ => Shape::Any,
        }
    }

    /// Its `type`, leaving out `null`.
    fn base_type(self) -> Option<&'a str> {
        match self.get("type")? {
            Value::String(t) => Some(t),
            Value::Array(types) => types
                .iter()
                .filter_map(Value::as_str)
                .find(|t| *t != "null"),
            _ => None,
        }
    }

    /// The strings it allows, if it allows only a list of strings: an
    /// `enum`, or forms that are each a string `const` or `enum`.
    fn choices(self) -> Option<Vec<(String, Option<&'a str>)>> {
        if let Some(values) = self.get("enum").and_then(Value::as_array) {
            let description = self.get("description").and_then(Value::as_str);
            return values
                .iter()
                .map(|value| Some((value.as_str()?.to_string(), description)))
                .collect();
        }
        let forms = self.non_null_forms();
        if forms.len() < 2 {
            return None;
        }
        let mut choices = Vec::new();
        for form in forms {
            let form = form.resolve();
            if let Some(value) = form.get("const") {
                let description = form.get("description").and_then(Value::as_str);
                choices.push((value.as_str()?.to_string(), description));
            } else {
                choices.extend(form.choices()?);
            }
        }
        Some(choices)
    }

    /// The value a new one starts as: its default, or the simplest value
    /// of its shape (an object with its required fields).
    pub fn new_value(self) -> Json {
        if let Some(default) = self
            .default_value()
            .or_else(|| self.resolve().default_value())
        {
            return Json::from_serde(default);
        }
        match self.shape() {
            Shape::Any => Json::Null,
            Shape::Bool => Json::Bool(false),
            Shape::Integer { min, .. } => {
                Json::Number(Number::Int(min.unwrap_or(0.0).max(0.0) as i64))
            }
            Shape::Number { min, .. } => Json::Number(Number::Float(min.unwrap_or(0.0).max(0.0))),
            Shape::String => Json::String(String::new()),
            Shape::Choice(choices) => Json::String(choices[0].0.clone()),
            Shape::Const(value) => Json::from_serde(value),
            Shape::Struct {
                properties,
                required,
            } => Json::Object(
                required
                    .iter()
                    .filter_map(|name| {
                        let field = self.resolve().with(properties.get(*name)?);
                        Some((name.to_string(), field.new_value()))
                    })
                    .collect(),
            ),
            Shape::Map(_) => Json::object(),
            Shape::List { items, min, .. } => {
                Json::Array((0..min.unwrap_or(0)).map(|_| items.new_value()).collect())
            }
            Shape::Variants(forms) => forms[0].new_value(),
        }
    }

    /// Whether `value` looks like one of these, enough to pick which of
    /// several forms it's written in.
    pub fn fits(self, value: &Json) -> bool {
        match (self.shape(), value) {
            (Shape::Any, _) => true,
            (Shape::Bool, Json::Bool(_)) => true,
            (Shape::Integer { .. }, Json::Number(Number::Int(_))) => true,
            (Shape::Number { .. }, Json::Number(_)) => true,
            (Shape::String, Json::String(_)) => true,
            (Shape::Choice(choices), Json::String(text)) => choices.iter().any(|(c, _)| c == text),
            (Shape::Const(expected), value) => Json::from_serde(expected) == *value,
            (
                Shape::Struct {
                    properties,
                    required,
                },
                Json::Object(members),
            ) => {
                let node = self.resolve();
                required.iter().all(|name| value.get(name).is_some())
                    && members.iter().all(|(key, member)| {
                        properties
                            .get(key)
                            .is_some_and(|field| node.with(field).fits_loosely(member))
                    })
            }
            (Shape::Map(_), Json::Object(_)) => true,
            (Shape::List { .. }, Json::Array(_)) => true,
            (Shape::Variants(forms), value) => forms.iter().any(|form| form.fits(value)),
            _ => false,
        }
    }

    /// [`Node::fits`] for a field: anything fits a constant tag but the
    /// value it names, and otherwise only its type is checked.
    fn fits_loosely(self, value: &Json) -> bool {
        match self.shape() {
            Shape::Const(_) => self.fits(value),
            _ => value == &Json::Null || self.fits(value),
        }
    }

    /// Which of `forms` `value` is written in: the first it fits, or else
    /// the first.
    pub fn pick(forms: &[Node<'a>], value: &Json) -> usize {
        forms.iter().position(|form| form.fits(value)).unwrap_or(0)
    }

    /// Switch representations without throwing away a value that the
    /// chosen form can already hold.
    pub fn switch_to(self, value: &Json) -> Json {
        if self.ref_name() == Some("SupportMap") {
            return Json::Object(vec![("solid".into(), Json::Bool(true))]);
        }
        match (self.shape(), value) {
            (
                Shape::List {
                    items, min: None, ..
                },
                Json::String(_),
            ) if items.fits(value) => Json::Array(vec![value.clone()]),
            (Shape::List { items, .. }, Json::String(_)) if items.ref_name() == Some("GrowDef") => {
                Json::Array(vec![Json::Object(vec![("feature".into(), value.clone())])])
            }
            (Shape::String, Json::Array(items)) if matches!(items.as_slice(),[Json::Object(fields)] if fields.len()==1 && fields[0].0=="feature" && self.fits(&fields[0].1)) => {
                items[0].get("feature").unwrap().clone()
            }
            (Shape::String, Json::Array(items)) if items.len() == 1 && self.fits(&items[0]) => {
                items[0].clone()
            }
            _ => self.new_value(),
        }
    }

    /// Show what the choice means. Fall back to the shape or fields for
    /// unfamiliar forms so the editor never shows Rust type names.
    pub fn label(self) -> String {
        let node = self.resolve();
        if let Shape::Struct { properties, .. } = node.shape() {
            for (key, field) in properties {
                if let Some(Value::String(tag)) = field.get("const") {
                    return format!("{key}: {tag}");
                }
            }
        }
        let label = match self.ref_name() {
            Some("SupportMap") => "a support rule",
            Some("MatcherDef") => "which blocks",
            Some("MatcherMap") => "matching rules",
            Some("OneOrMany") => "any of",
            Some("NotCondition") => "none of",
            Some("MixedAttribute") => "from materials",
            Some("BoundTexture") => "with materials",
            Some("PropertySpec") => "property settings",
            Some("PlaceFrom") => "direction",
            Some("PlaceSpec") => "by direction",
            Some("TrunkFormDef") => "trunk and crown",
            Some("StructureFormDef") => "from structure",
            Some("ScriptFormDef") => "from script",
            Some("MachineRecipesSpec") => "recipe settings",
            Some("SlotGroupSpec") => "slot settings",
            _ => "",
        };
        if !label.is_empty() {
            return label.into();
        }
        match node.shape() {
            Shape::Any => "anything".into(),
            Shape::Bool => "yes or no".into(),
            Shape::Integer { .. } => "whole number".into(),
            Shape::Number { .. } => "number".into(),
            Shape::String => "text".into(),
            Shape::Choice(_) => "one of".into(),
            Shape::Const(value) => value.to_string(),
            Shape::Struct { properties, .. } => {
                let names: Vec<&str> = properties.keys().map(String::as_str).take(3).collect();
                format!("{{ {} }}", names.join(", "))
            }
            Shape::Map(_) => "{ name: … }".into(),
            Shape::List { .. } => "list".into(),
            Shape::Variants(_) => "one of".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use defaria_core::content::DefKind;

    use super::*;

    #[test]
    fn a_blocks_fields_have_their_shapes() {
        let schema = DefKind::Blocks.schema();
        let root = Node::root(schema.as_value());
        let Shape::Struct { properties, .. } = root.shape() else {
            panic!("a block is an object");
        };
        let field = |name: &str| root.with(&properties[name]);
        assert!(matches!(field("double_sided").shape(), Shape::Bool));
        assert!(field("model").nullable());
        assert!(matches!(field("model").shape(), Shape::String));
        assert!(matches!(field("render").shape(), Shape::Choice(_)));
        assert!(matches!(
            field("light").shape(),
            Shape::List { min: Some(3), .. }
        ));
        let Shape::Map(texture) = field("textures").shape() else {
            panic!("textures are by slot");
        };
        let Shape::Variants(forms) = texture.shape() else {
            panic!("a texture is a name or a bound texture");
        };
        let bound = Json::parse("{ texture: 'log', materials: { wood: 'oak' } }").unwrap();
        assert_eq!(Node::pick(&forms, &Json::String("stone".into())), 0);
        assert_eq!(Node::pick(&forms, &bound), 1);
        assert_eq!(field("item").new_value(), Json::Bool(true));
    }

    #[test]
    fn a_feature_id_fits_the_list_form_too() {
        let schema = DefKind::Planets.schema();
        let root = Node::root(schema.as_value());
        let Shape::Variants(forms) = root
            .with(&schema.as_value()["$defs"]["FeatureChoiceDef"])
            .shape()
        else {
            panic!()
        };
        let id = Json::String("ruin".into());
        let list = forms[1].switch_to(&id);
        assert_eq!(list, Json::parse("[{feature:'ruin'}]").unwrap());
        assert_eq!(forms[0].switch_to(&list), id);
    }

    #[test]
    fn plain_choices_hold_on_to_their_values() {
        let schema = DefKind::Blocks.schema();
        let root = Node::root(schema.as_value());
        let forms = |name: &str| {
            let Shape::Variants(forms) = root.with(&schema.as_value()["$defs"][name]).shape()
            else {
                panic!("{name}")
            };
            forms
        };
        for (def, labels) in [
            ("SupportsDef", vec!["which blocks", "a support rule"]),
            ("MatcherDef", vec!["text", "list", "matching rules"]),
            ("Attribute", vec!["number", "from materials"]),
            ("Condition", vec!["any of", "none of"]),
        ] {
            assert_eq!(
                forms(def).iter().map(|f| f.label()).collect::<Vec<_>>(),
                labels
            );
        }
        let support = forms("SupportsDef");
        let rule = support[1].switch_to(&Json::String("block".into()));
        assert_eq!(rule, Json::parse("{solid:true}").unwrap());
        assert_eq!(Node::pick(&support, &rule), 1);
        let choices = forms("OneOrMany");
        let west = Json::String("west".into());
        let list = choices[1].switch_to(&west);
        assert_eq!(list, Json::Array(vec![west.clone()]));
        assert_eq!(choices[0].switch_to(&list), west);
    }

    #[test]
    fn tagged_forms_are_told_apart_by_their_tag() {
        let schema = DefKind::Features.schema();
        let root = Node::root(schema.as_value());
        // A feature is a tree or a block, told apart by its `type`.
        let Shape::Variants(forms) = root.shape() else {
            panic!("a feature has forms");
        };
        assert!(forms.len() >= 2);
        for form in &forms {
            let label = form.label();
            let tag = label
                .strip_prefix("type: ")
                .unwrap_or_else(|| panic!("{label}"));
            let new = form.new_value();
            assert_eq!(new.get("type"), Some(&Json::String(tag.into())));
            assert_eq!(forms[Node::pick(&forms, &new)].label(), label);
        }
    }

    /// Every shape in every kind's schema is one the form can show, and
    /// each makes a new value that fits it.
    #[test]
    fn new_values_fit_their_schema() {
        for kind in DefKind::ALL {
            let schema = kind.schema();
            let root = Node::root(schema.as_value());
            let defs = schema.as_value()["$defs"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            for (name, def) in defs.iter() {
                let node = root.with(def);
                let value = node.new_value();
                assert!(node.fits(&value), "{kind:?} {name}: {value:?}");
            }
            assert!(root.fits(&root.new_value()), "{kind:?}");
        }
    }
}
