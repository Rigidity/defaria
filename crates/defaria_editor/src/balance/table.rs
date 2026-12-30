//! The balance table apart from how it's drawn: its rows and columns, read
//! from the mods' files, with what the game's own loader makes of them
//! beside what's written.
//!
//! Nothing here knows a mod's content. The columns are fields of the mod
//! formats, and one for each stat, food, tank and slot group the files name.

mod groups;

use std::collections::{BTreeMap, BTreeSet};

use defaria_core::content::{Content, DefKind, Property, title_case};
use schemars::Schema;

use super::source::{Source, Sources};
use crate::{
    project::FileRef,
    refs::{RefIndex, RefKind},
    schema::{Node, Shape},
    value::{Json, Number, Step, parse_path, path_text},
    write,
};

/// A set of rows worth comparing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Group {
    #[default]
    Materials,
    Tools,
    Machines,
    Conduits,
    Items,
    Blocks,
    Recipes,
}

impl Group {
    pub const ALL: [Group; 7] = [
        Group::Materials,
        Group::Tools,
        Group::Machines,
        Group::Conduits,
        Group::Items,
        Group::Blocks,
        Group::Recipes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Materials => "Materials",
            Group::Tools => "Tools",
            Group::Machines => "Machines",
            Group::Conduits => "Wires & pipes",
            Group::Items => "Items",
            Group::Blocks => "Blocks",
            Group::Recipes => "Recipes",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Group::Materials => {
                "Every material's own numbers. Tools, wires and blocks made of it are worked out from these."
            }
            Group::Tools => {
                "Every tool in each material that changes what it does, and the player's bare hands."
            }
            Group::Machines => "What machines hold, draw, make and move.",
            Group::Conduits => {
                "Wires, pipes and tubes in each material that changes what they carry."
            }
            Group::Items => {
                "Every item, with food, fuel and what's worn, and the blocks whose items have stats."
            }
            Group::Blocks => "Every block. A block made of several materials shows a range.",
            Group::Recipes => "What recipes take, make and cost.",
        }
    }

    /// Reads its label, in any case, or its first word.
    pub fn parse(text: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|group| {
            let label = group.label().to_lowercase();
            label == text || label.split(' ').next() == Some(text)
        })
    }
}

/// Which row: a file, and which of its states, where it has a row for
/// several (`head=mymod:gold`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowKey {
    pub file: FileRef,
    pub state: String,
}

impl RowKey {
    pub fn of(file: &FileRef) -> RowKey {
        RowKey {
            file: file.clone(),
            state: String::new(),
        }
    }
}

/// A place in the table.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub group: Group,
    pub row: RowKey,
    pub column: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    /// The path of the field it shows, or `=` and a name for one that's
    /// worked out.
    pub id: String,
    pub title: String,
    pub unit: &'static str,
    pub help: String,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub key: RowKey,
    pub name: String,
    /// Its file's path, with its mod's folder if others have rows too.
    pub detail: String,
    /// Why it can't be read, if it can't.
    pub problem: Option<String>,
    pub unsaved: bool,
    /// Other mods' patches of it, which change what the game uses.
    pub patches: Vec<FileRef>,
    /// One for each column.
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone)]
pub enum Cell {
    /// It has no such number, and why.
    Blank(String),
    Text(String),
    Number(Box<Value>),
}

/// A number in the table.
#[derive(Debug, Clone)]
pub struct Value {
    pub shown: Shown,
    /// Its unit, where a column has several.
    pub unit: String,
    /// What typing in it changes. Without it, it can't be changed here.
    pub field: Option<Field>,
    /// Where it comes from, in words.
    pub note: String,
    /// Where to change it, when that's another cell.
    pub from: Option<Place>,
    /// What's saved, when that's something else: the number as text, or
    /// `not set`.
    pub saved: Option<String>,
}

/// How a number comes to be what it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// In the file: its number, and that as text.
    Written(f64, String),
    /// The file leaves it out, and the game uses this (from least to most).
    /// `None` until the loader has said.
    Default(Option<(f64, f64)>),
    /// The file leaves it out, and it has none: not the same as 0.
    Missing,
    /// Worked out by the game from other numbers, from least to most.
    Worked(f64, f64),
}

/// A number in a file that can be typed over.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub path: Vec<Step>,
    pub integer: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Whether it can be left out, which goes back to its default.
    pub optional: bool,
}

impl Field {
    /// The part of the file an edit of it is an edit of, so must be as it
    /// was: itself, or the whole entry of a list it's in, since another
    /// entry may take its place.
    pub fn guard(&self) -> &[Step] {
        let list = (self.path.iter()).rposition(|step| matches!(step, Step::Index(_)));
        &self.path[..list.map_or(self.path.len(), |index| index + 1)]
    }

    /// Reads what was typed: a number, or `None` to leave the field out.
    pub fn read(&self, text: &str) -> Result<Option<Json>, String> {
        let text = text.trim();
        if text.is_empty() {
            return if self.optional {
                Ok(None)
            } else {
                Err("It needs a number".into())
            };
        }
        let number = match text.parse::<i64>() {
            Ok(whole) => Number::Int(whole),
            Err(_) => match text.parse::<f64>() {
                // The game keeps most as `f32`.
                Ok(number) if (number as f32).is_finite() => Number::Float(number),
                _ => return Err(format!("`{text}` isn't a number")),
            },
        };
        if self.integer && !matches!(number, Number::Int(_)) {
            return Err(format!("`{text}` isn't a whole number"));
        }
        let value = number.as_f64();
        if let Some(min) = self.min.filter(|min| value < *min) {
            return Err(format!("It must be at least {}", tidy(min)));
        }
        if let Some(max) = self.max.filter(|max| value > *max) {
            return Err(format!("It must be at most {}", tidy(max)));
        }
        Ok(Some(Json::Number(number)))
    }
}

impl Cell {
    /// What to sort it by: the least it is, or the most.
    pub fn number(&self, most: bool) -> Option<f64> {
        let Cell::Number(value) = self else {
            return None;
        };
        match value.shown {
            Shown::Written(number, _) => Some(number),
            Shown::Default(Some((low, high))) | Shown::Worked(low, high) => {
                Some(if most { high } else { low })
            }
            Shown::Default(None) | Shown::Missing => None,
        }
    }

    /// What it says, without its colour.
    pub fn text(&self) -> String {
        match self {
            Cell::Blank(_) => String::new(),
            Cell::Text(text) => text.clone(),
            Cell::Number(value) => {
                let range = |low: f64, high: f64| {
                    if tidy(low) == tidy(high) {
                        tidy(low)
                    } else {
                        format!("{} – {}", tidy(low), tidy(high))
                    }
                };
                let number = match &value.shown {
                    Shown::Written(_, text) => text.clone(),
                    Shown::Default(Some((low, high))) | Shown::Worked(low, high) => {
                        range(*low, *high)
                    }
                    Shown::Default(None) => "default".into(),
                    Shown::Missing => "—".into(),
                };
                if value.unit.is_empty() {
                    number
                } else {
                    format!("{number} {}", value.unit)
                }
            }
        }
    }

    /// Whether it's a reason to show its column: something a file says, or
    /// that's worked out from what one says.
    fn counts(&self) -> bool {
        match self {
            Cell::Blank(_) => false,
            Cell::Text(text) => !text.is_empty(),
            Cell::Number(value) => {
                matches!(value.shown, Shown::Written(..) | Shown::Worked(..))
            }
        }
    }
}

/// A number that was worked out, to four significant figures: the inputs
/// have fewer, and `f32`s have noise after about seven.
pub fn tidy(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{}", value + 0.0);
    }
    let digits = 3 - value.abs().log10().floor() as i32;
    if digits <= 0 {
        return format!("{value:.0}");
    }
    let text = format!("{value:.*}", digits as usize);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A group's rows and columns.
#[derive(Debug, Clone, Default)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

impl Table {
    pub fn row(&self, key: &RowKey) -> Option<&Row> {
        self.rows.iter().find(|row| row.key == *key)
    }

    pub fn column(&self, id: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.id == id)
    }

    pub fn cell(&self, key: &RowKey, column: &str) -> Option<&Cell> {
        self.row(key)?.cells.get(self.column(column)?)
    }
}

/// A field's path: written out (`tool.damage`), or its steps where one is a
/// name from a file, which may be a number or have slashes in it.
trait Path {
    fn steps(&self) -> Vec<Step>;
}

impl Path for str {
    fn steps(&self) -> Vec<Step> {
        parse_path(self)
    }
}

impl Path for String {
    fn steps(&self) -> Vec<Step> {
        parse_path(self)
    }
}

impl Path for [Step] {
    fn steps(&self) -> Vec<Step> {
        self.to_vec()
    }
}

/// The steps to `key` of the map at `map`, and on to `rest` in it.
fn under(map: &str, key: &str, rest: &str) -> Vec<Step> {
    [
        parse_path(map),
        vec![Step::Key(key.into())],
        parse_path(rest),
    ]
    .concat()
}

/// A path as text, as columns are named.
fn id_of_path(path: &[Step]) -> String {
    path_text(path).trim_start_matches('.').to_string()
}

/// What the table's made from.
pub struct Facts<'a> {
    pub sources: &'a Sources,
    pub refs: &'a RefIndex,
    /// What the loader made of the files, if it has.
    pub content: Option<&'a Content>,
    /// Whether that's of the files as they are now.
    pub current: bool,
}

/// What the game uses for a number, and why.
#[derive(Clone, Default)]
struct Known {
    range: Option<(f64, f64)>,
    note: String,
    from: Option<Place>,
}

impl Known {
    fn one(value: impl Into<f64>) -> Known {
        let value = value.into();
        Known {
            range: Some((value, value)),
            ..Known::default()
        }
    }

    fn maybe(value: Option<impl Into<f64>>) -> Known {
        value.map_or_else(Known::default, Known::one)
    }

    fn note(self, note: impl Into<String>) -> Known {
        Known {
            note: note.into(),
            ..self
        }
    }

    /// The range of what `values` says of each named state. States may share
    /// a name, which then has a range of its own.
    fn over(values: impl Iterator<Item = (String, f64)>) -> Known {
        let mut range: Option<(f64, f64)> = None;
        let mut named: Vec<(String, (f64, f64))> = Vec::new();
        let with = |(low, high): (f64, f64), value: f64| (low.min(value), high.max(value));
        for (name, value) in values {
            range = Some(with(range.unwrap_or((value, value)), value));
            match named.iter_mut().find(|(known, _)| *known == name) {
                Some((_, range)) => *range = with(*range, value),
                None => named.push((name, (value, value))),
            }
        }
        const SHOWN: usize = 12;
        let more = named.len().saturating_sub(SHOWN);
        let mut note = String::new();
        if range.is_some_and(|(low, high)| low != high) {
            note = (named.iter().take(SHOWN))
                .map(|(name, (low, high))| match (tidy(*low), tidy(*high)) {
                    (low, high) if low == high => format!("{name}: {low}"),
                    (low, high) => format!("{name}: {low} – {high}"),
                })
                .collect::<Vec<_>>()
                .join("\n");
            if more > 0 {
                note += &format!("\nand {more} more");
            }
        }
        Known {
            range,
            note,
            from: None,
        }
    }
}

/// A file as rows are made of it.
struct Subject<'a> {
    file: &'a FileRef,
    value: &'a Json,
    saved: Option<&'a Option<Json>>,
    schema: Node<'a>,
    patched: bool,
    /// Whether the loader has read it as it is now, and could make it.
    made: bool,
}

const NOT_LOADED: &str = "The loader hasn't made it: see Problems";

impl<'a> Subject<'a> {
    fn at(&self, path: &(impl Path + ?Sized)) -> Option<&'a Json> {
        self.value.at(&path.steps())
    }

    /// The number at `path`: what the file says, with what the game uses
    /// (`known`) for one it leaves out or works out.
    fn cell(&self, path: &(impl Path + ?Sized), known: Known) -> Cell {
        let steps = path.steps();
        let found = find_field(self.schema, &steps);
        let field = found.and_then(|(node, required)| {
            let (integer, min, max) = numeric(node)?;
            Some(Field {
                path: steps.clone(),
                integer,
                min,
                max,
                optional: !required,
            })
        });
        let mut cell = Value {
            shown: Shown::Missing,
            unit: String::new(),
            field,
            note: String::new(),
            from: None,
            saved: self.saved(&steps),
        };
        match self.value.at(&steps) {
            Some(value @ Json::Number(number)) => {
                let number = number.as_f64();
                cell.shown = Shown::Written(number, write::inline(value));
                if self.patched
                    && self.made
                    && let Some((low, high)) = known.range
                    && (low - number).abs().max((high - number).abs())
                        > 1e-6 * number.abs().max(1.0)
                {
                    cell.note = format!("Patched: the game uses {}", tidy(low));
                }
            }
            Some(_) => {
                // Written some other way: an average of materials' stats, a
                // range. Its own page changes that.
                cell.field = None;
                let Some((low, high)) = known.range else {
                    return Cell::Blank(NOT_LOADED.into());
                };
                cell.shown = Shown::Worked(low, high);
                cell.note = known.note;
                cell.from = known.from;
                // How it's written isn't a number to compare it with.
                cell.saved = None;
            }
            None => {
                let (_, parent) = steps.split_last().expect("a field has a name");
                match (parent.is_empty(), self.value.at(parent)) {
                    (true, _) | (_, Some(Json::Object(_))) => {}
                    // Its parent is in a shorter form, or isn't there.
                    (_, Some(_)) => {
                        cell.field = None;
                        cell.note = format!(
                            "`{}` is written in its short form. Give it settings in its page to change this.",
                            id_of_path(parent)
                        );
                    }
                    (_, None) => {
                        return Cell::Blank(format!("It has no `{}`", id_of_path(parent)));
                    }
                }
                if known.range.is_some() || !self.made {
                    cell.shown = Shown::Default(known.range);
                }
                if cell.note.is_empty() {
                    cell.note = known.note;
                }
                cell.from = known.from;
            }
        }
        Cell::Number(Box::new(cell))
    }

    /// One of a map's numbers, which the map can be made for: a material's
    /// stat.
    fn stat(&self, map: &str, name: &str, known: Known) -> Cell {
        let steps = under(map, name, "");
        if self.at(map).is_some() {
            return self.cell(&steps[..], known);
        }
        let shown = match known.range {
            Some(range) => Shown::Default(Some(range)),
            None => Shown::Missing,
        };
        Cell::Number(Box::new(Value {
            shown,
            unit: String::new(),
            saved: self.saved(&steps),
            field: Some(Field {
                path: steps,
                integer: false,
                min: None,
                max: None,
                optional: true,
            }),
            note: known.note,
            from: known.from,
        }))
    }

    /// What's saved at `path`, if that isn't what's here.
    fn saved(&self, path: &[Step]) -> Option<String> {
        let Some(saved) = self.saved?.as_ref() else {
            return (self.value.at(path).is_some()).then(|| "nothing that reads".into());
        };
        let saved = saved.at(path);
        (saved != self.value.at(path)).then(|| match saved {
            Some(value) => write::inline(value),
            None => "not set".into(),
        })
    }
}

/// Only fields that accept fractional values can treat 3 and 3.0 as
/// different spellings of the same number. Preserve signed zero and
/// don't round large integers when comparing.
pub(crate) fn same_number(
    file: &FileRef,
    path: &[Step],
    a: Option<&Json>,
    b: Option<&Json>,
) -> bool {
    match (a, b) {
        (Some(Json::Number(Number::Int(i))), Some(Json::Number(Number::Float(f))))
        | (Some(Json::Number(Number::Float(f))), Some(Json::Number(Number::Int(i)))) => {
            (*i as f64).to_bits() == f.to_bits()
                && *f as i128 == i128::from(*i)
                && crate::editor::Editor::schema_of(file).is_some_and(|schema| {
                    find_field(Node::root(schema.as_value()), path)
                        .and_then(|(node, _)| numeric(node))
                        .is_some_and(|(integer, _, _)| !integer)
                })
        }
        _ => a == b,
    }
}

/// The schema of what's at `path`, through whichever forms have it, and
/// whether it must be there.
fn find_field<'a>(node: Node<'a>, path: &[Step]) -> Option<(Node<'a>, bool)> {
    let Some((step, rest)) = path.split_first() else {
        return Some((node, false));
    };
    let last = |(field, required): (Node<'a>, bool)| {
        if rest.is_empty() {
            Some((field, required))
        } else {
            find_field(field, rest)
        }
    };
    match (node.shape(), step) {
        (
            Shape::Struct {
                properties,
                required,
            },
            Step::Key(key),
        ) => {
            let field = properties.get(key)?;
            last((node.resolve().with(field), required.contains(&key.as_str())))
        }
        (Shape::Map(values), Step::Key(_)) => last((values, false)),
        (Shape::List { items, .. }, Step::Index(_)) => last((items, true)),
        (Shape::Variants(forms), _) => forms.into_iter().find_map(|form| find_field(form, path)),
        _ => None,
    }
}

/// Whether a field that can be a number is a whole one, and its limits.
fn numeric(node: Node) -> Option<(bool, Option<f64>, Option<f64>)> {
    match node.shape() {
        Shape::Integer { min, max } => Some((true, min, max)),
        Shape::Number { min, max } => Some((false, min, max)),
        Shape::Variants(forms) => forms.into_iter().find_map(numeric),
        _ => None,
    }
}

/// An attribute written as an average or sum of materials' stats.
struct Mixed<'a> {
    base: f64,
    stat: &'a str,
    default: Option<f64>,
    /// How much each property's material counts.
    shares: Vec<(&'a str, f64)>,
    sum: bool,
}

impl<'a> Mixed<'a> {
    /// `own` is the stat it averages unless it names one.
    fn read(value: Option<&'a Json>, own: &'a str) -> Option<Mixed<'a>> {
        let value = value?;
        let number = |value: Option<&Json>| match value {
            Some(Json::Number(number)) => Some(number.as_f64()),
            _ => None,
        };
        let Json::Object(shares) = value.get("materials")? else {
            return None;
        };
        Some(Mixed {
            base: number(value.get("base")).unwrap_or(1.0),
            stat: value.get("stat").and_then(Json::as_str).unwrap_or(own),
            default: number(value.get("default")),
            shares: (shares.iter())
                .filter_map(|(property, share)| Some((property.as_str(), number(Some(share))?)))
                .collect(),
            sum: value.get("sum") == Some(&Json::Bool(true)),
        })
    }

    /// How it comes to be what it is in the state with these values, and
    /// the cell of the material that counts most.
    fn explain(
        &self,
        values: &[(String, String)],
        content: &Content,
        refs: &RefIndex,
    ) -> (String, Option<Place>) {
        let material_of = |property: &str| {
            let (_, id) = values.iter().find(|(name, _)| name == property)?;
            content.materials.get(id)
        };
        let mut parts = Vec::new();
        let mut most: Option<(f64, &str)> = None;
        let several = self.shares.len() > 1;
        for &(property, share) in &self.shares {
            let Some(material) = material_of(property) else {
                continue;
            };
            let value = match (material.stat(self.stat), self.default) {
                (Some(value), _) => tidy(f64::from(value)),
                (None, Some(default)) => format!("not set, so {}", tidy(default)),
                (None, None) => continue,
            };
            let times = if several || share != 1.0 {
                format!(", counted {}×", tidy(share))
            } else {
                String::new()
            };
            parts.push(format!(
                "{}'s {} ({value}){times}",
                material.name, self.stat
            ));
            if most.is_none_or(|(counts, _)| share > counts) {
                most = Some((share, &material.id));
            }
        }
        let mut how = self.of(&parts);
        if self.base != 1.0 {
            how += &format!(". The {} is its own", tidy(self.base));
        }
        // With no material that has it, there's no column of it to go to.
        let set = content
            .materials
            .values()
            .any(|m| m.stat(self.stat).is_some());
        let from = most.filter(|_| set).and_then(|(_, id)| {
            let kind = RefKind::Def(DefKind::Materials);
            let file = refs.defs.get(&(kind, id.to_string()))?;
            Some(Place {
                group: Group::Materials,
                row: RowKey::of(file),
                column: stat_column(self.stat),
            })
        });
        (how, from)
    }

    /// Whether these states have different materials for it to count.
    fn varies(&self, states: &[Values]) -> bool {
        fn of<'v>(values: Values<'v>, property: &str) -> Option<&'v str> {
            let (_, value) = values.iter().find(|(name, _)| name == property)?;
            Some(value)
        }
        self.shares.iter().any(|(property, _)| {
            (states.windows(2)).any(|pair| of(pair[0], property) != of(pair[1], property))
        })
    }

    /// How it's worked out, whatever its materials are.
    fn formula(&self) -> String {
        let parts: Vec<String> = (self.shares.iter())
            .map(|(property, share)| {
                let times = if self.shares.len() > 1 || *share != 1.0 {
                    format!(", counted {}×", tidy(*share))
                } else {
                    String::new()
                };
                format!("its {property} material's {}{times}", self.stat)
            })
            .collect();
        self.of(&parts)
    }

    fn of(&self, parts: &[String]) -> String {
        let how = match (parts.len() > 1, self.sum) {
            (true, true) => "the sum of ",
            (true, false) => "the average of ",
            (false, _) => "",
        };
        let times = if self.base == 1.0 {
            String::new()
        } else {
            format!("{} × ", tidy(self.base))
        };
        format!("{times}{how}{}", parts.join(" and "))
    }
}

/// A state's properties and their values.
type Values<'a> = &'a [(String, String)];

/// How `known`, the number at `path`, comes to be what it is, if it's an
/// average of materials' stats (of `own`, unless it names one): from which
/// materials, if they're the same in all the `states` it's the number of, or
/// in general.
fn explained(
    facts: &Facts,
    subject: &Subject,
    path: &[Step],
    own: &str,
    states: &[Values],
    mut known: Known,
) -> Known {
    if let Some(mixed) = Mixed::read(subject.at(path), own)
        && let (Some(content), Some(values)) = (facts.content, states.first())
    {
        if !known.note.is_empty() {
            known.note = format!("{}\n{}", mixed.formula(), known.note);
        } else if mixed.varies(states) {
            known.note = format!("{}, the same in each", mixed.formula());
        } else {
            (known.note, known.from) = mixed.explain(values, content, facts.refs);
        }
    }
    known
}

/// The Materials column a stat averaged from materials is in.
fn stat_column(stat: &str) -> String {
    if defaria_core::content::BUILT_IN_STATS.contains(&stat) {
        stat.to_string()
    } else {
        format!("stats.{stat}")
    }
}

/// The states worth a row of their own: every combination of the
/// properties that change `what`, with the others at their defaults.
fn telling_states<'a, S: Copy, T: PartialEq>(
    properties: &[Property],
    states: impl Iterator<Item = Values<'a>>,
    state: impl Fn(&[(&str, &str)]) -> Option<S>,
    what: impl Fn(S) -> T,
) -> Vec<(S, String)> {
    // An optional material may only affect an average when another
    // property is away from its default. Compare each state with the
    // one that resets just that property.
    let mut telling = vec![false; properties.len()];
    let mut rows = Vec::new();
    for values in states {
        let mut at: Vec<_> = values
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        let Some(current) = state(&at) else { continue };
        let actual = what(current);
        for (i, property) in properties.iter().enumerate() {
            if telling[i] || at[i].1 == property.values[0] {
                continue;
            }
            let saved = at[i].1;
            at[i].1 = &property.values[0];
            telling[i] = state(&at).is_some_and(|other| what(other) != actual);
            at[i].1 = saved;
        }
        rows.push((current, values));
    }
    rows.into_iter()
        .filter_map(|(current, values)| {
            let mut label = Vec::new();
            for (i, (name, value)) in values.iter().enumerate() {
                if telling[i] {
                    label.push(format!("{name}={value}"));
                } else if *value != properties[i].values[0] {
                    return None;
                }
            }
            Some((current, label.join(",")))
        })
        .collect()
}

/// Whether a state with these `values` is one of those a row that
/// [`telling_states`] labelled `label` is for.
fn is_labelled(values: Values, label: &str) -> bool {
    parts(label).all(|part| (values.iter()).any(|(name, value)| (&name[..], &value[..]) == part))
}

/// Every key of the map at `path` in any of these files.
fn keys<'a>(files: impl Iterator<Item = (&'a FileRef, &'a Source)>, path: &str) -> Vec<String> {
    let path = parse_path(path);
    let mut keys = BTreeSet::new();
    for (_, source) in files {
        if let Ok(value) = &source.value
            && let Some(Json::Object(members)) = value.at(&path)
        {
            keys.extend(members.iter().map(|(key, _)| key.clone()));
        }
    }
    keys.into_iter().collect()
}

/// A table being made: its columns first, then rows' cells by column id.
struct Builder<'a> {
    facts: &'a Facts<'a>,
    schemas: BTreeMap<DefKind, Schema>,
    /// Each with whether it's shown though no row has anything in it.
    columns: Vec<(Column, bool)>,
    rows: Vec<Row>,
}

/// A row's cells, by column id.
type Cells = BTreeMap<String, Cell>;

impl<'a> Builder<'a> {
    fn new(facts: &'a Facts<'a>, kinds: &[DefKind]) -> Builder<'a> {
        Builder {
            facts,
            schemas: kinds.iter().map(|kind| (*kind, kind.schema())).collect(),
            columns: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// Adds a column of the field at `path` in files of `kind`, whose help is
    /// the format's own.
    fn field(
        &mut self,
        kind: DefKind,
        path: &(impl Path + ?Sized),
        title: &str,
        unit: &'static str,
    ) {
        let path = path.steps();
        let help = find_field(Node::root(self.schemas[&kind].as_value()), &path)
            .and_then(|(node, _)| node.description())
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        self.columns.push((
            Column {
                id: id_of_path(&path),
                title: title.into(),
                unit,
                help,
            },
            false,
        ));
    }

    /// Adds a column that no field is behind on its own.
    fn worked(&mut self, id: &str, title: &str, unit: &'static str, help: &str) {
        self.columns.push((
            Column {
                id: id.into(),
                title: title.into(),
                unit,
                help: help.into(),
            },
            false,
        ));
    }

    /// Adds a column of a stat its mod defines, so the format has no help
    /// for.
    fn stat(&mut self, stat: &str) {
        self.worked(
            &format!("stats.{stat}"),
            &title_case(stat),
            "",
            &format!("The stat `{stat}`, which means what the mods make of it"),
        );
    }

    /// Keeps the last column though no file sets it.
    fn always(&mut self) {
        if let Some((_, always)) = self.columns.last_mut() {
            *always = true;
        }
    }

    /// Says what the last column is better than the format's own help, which
    /// is about the field wherever it's used.
    fn help(&mut self, help: &str) {
        if let Some((column, _)) = self.columns.last_mut() {
            column.help = help.into();
        }
    }

    fn id_of(&self, file: &FileRef) -> String {
        self.facts.refs.id_of(file).unwrap_or_default()
    }

    /// The files of `kind`, each with what rows are made of it from, or a
    /// row saying why it can't be read.
    fn subjects<'b>(&'b self, kind: DefKind) -> Vec<Subject<'b>> {
        self.facts
            .sources
            .of(kind)
            .filter_map(|(file, source)| {
                let id = self.id_of(file);
                let made = self.facts.content.is_some_and(|content| match kind {
                    DefKind::Materials => content.materials.contains_key(&id),
                    DefKind::Items => content.item(&id).is_some(),
                    DefKind::Blocks => content.block(&id).is_some(),
                    DefKind::Players => content.players.contains_key(&id),
                    _ => (content.recipes.iter()).any(|recipe| recipe.template() == id),
                });
                Some(Subject {
                    file,
                    value: source.value.as_ref().ok()?,
                    saved: source.unsaved_over.as_ref(),
                    schema: Node::root(self.schemas[&kind].as_value()),
                    patched: !patches(self.facts.refs, file).is_empty(),
                    made: made && self.facts.current,
                })
            })
            .collect()
    }

    /// Adds to the names of rows of one file that share one the materials
    /// that make them different, as the game does: `Iron Drill (Body: Copper)`.
    fn tell_apart(&mut self) {
        let mut named: BTreeMap<(FileRef, String), Vec<usize>> = BTreeMap::new();
        for (i, row) in self.rows.iter().enumerate() {
            let name = (row.key.file.clone(), row.name.clone());
            named.entry(name).or_default().push(i);
        }
        for alike in named.into_values().filter(|alike| alike.len() > 1) {
            let states: Vec<String> = (alike.iter())
                .map(|&i| self.rows[i].key.state.clone())
                .collect();
            let differs = |property: &str, value: &str| {
                (states.iter()).any(|state| !parts(state).any(|part| part == (property, value)))
            };
            for (i, state) in alike.into_iter().zip(&states) {
                let told: Vec<String> = parts(state)
                    .filter(|(property, value)| differs(property, value))
                    .map(|(property, value)| {
                        let material =
                            (self.facts.content).and_then(|content| content.materials.get(value));
                        let value = material.map_or(value, |material| &material.name);
                        format!("{}: {value}", title_case(property))
                    })
                    .collect();
                if !told.is_empty() {
                    self.rows[i].name += &format!(" ({})", told.join(", "));
                }
            }
        }
    }

    fn finish(
        mut self,
        mut rows: Vec<(RowKey, Option<String>, Cells)>,
        kinds: &[DefKind],
    ) -> Table {
        // A file that doesn't read has a row that says so, in every group
        // it may be in.
        for kind in kinds {
            for (file, source) in self.facts.sources.of(*kind) {
                if source.value.is_err() {
                    rows.push((RowKey::of(file), None, Cells::new()));
                }
            }
        }
        let mods: BTreeSet<&str> = (rows.iter())
            .map(|(key, ..)| key.file.module.as_str())
            .collect();
        let several = mods.len() > 1;
        for (key, name, mut cells) in rows {
            let source = &self.facts.sources.files[&key.file];
            let problem = source.value.as_ref().err().cloned();
            let blank = if problem.is_some() {
                "Its JSON5 doesn't read"
            } else {
                "It has no such number"
            };
            let cells = (self.columns.iter())
                .map(|(column, _)| {
                    cells
                        .remove(&column.id)
                        .unwrap_or_else(|| Cell::Blank(blank.into()))
                })
                .collect();
            let path = key.file.path.trim_end_matches(".json5");
            let detail = if several {
                format!("{}/{path}", key.file.module)
            } else {
                path.to_string()
            };
            let written = (source.value.as_ref().ok())
                .and_then(|value| value.get("name")?.as_str())
                .filter(|name| !name.contains('{'));
            self.rows.push(Row {
                name: name
                    .or_else(|| Some(written?.to_string()))
                    .unwrap_or_else(|| title_case(key.file.name())),
                detail,
                problem,
                unsaved: source.unsaved_over.is_some(),
                patches: patches(self.facts.refs, &key.file),
                cells,
                key,
            });
        }
        self.tell_apart();
        let shown: Vec<bool> = (self.columns.iter().enumerate())
            .map(|(i, (_, always))| *always || self.rows.iter().any(|row| row.cells[i].counts()))
            .collect();
        for row in &mut self.rows {
            let mut shown = shown.iter();
            row.cells.retain(|_| *shown.next().unwrap());
        }
        let mut shown = shown.iter();
        self.columns.retain(|_| *shown.next().unwrap());
        Table {
            columns: self.columns.into_iter().map(|(column, _)| column).collect(),
            rows: self.rows,
        }
    }
}

/// The property values of a row's state, by property.
fn parts(state: &str) -> impl Iterator<Item = (&str, &str)> {
    state.split(',').filter_map(|part| part.split_once('='))
}

fn patches(refs: &RefIndex, file: &FileRef) -> Vec<FileRef> {
    refs.uses
        .get(file)
        .into_iter()
        .flatten()
        .filter(|reference| reference.patch)
        .map(|reference| reference.file.clone())
        .collect()
}

/// Makes `group`'s table.
pub fn build(group: Group, facts: &Facts) -> Table {
    match group {
        Group::Materials => groups::materials(facts),
        Group::Tools => groups::tools(facts),
        Group::Machines => groups::machines(facts),
        Group::Conduits => groups::conduits(facts),
        Group::Items => groups::items(facts),
        Group::Blocks => groups::blocks(facts),
        Group::Recipes => groups::recipes(facts),
    }
}
