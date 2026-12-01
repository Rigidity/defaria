//! Writing a value as JSON5, in the style the base game's files are
//! written in: two-space indents, keys unquoted where they can be, strings
//! in double quotes, and anything that fits on its line kept on it
//! (`{ image: "leaves", material: "$wood" }`), the rest one item a line
//! with a comma after each.
//!
//! Comments aren't kept: the editor holds values, not text, so a file it
//! saves loses them (keeping them isn't a goal for now; see #280).

use std::fmt::Write;

use crate::value::{Json, Number};

/// How wide a line may get before what's on it is broken over lines.
pub const WIDTH: usize = 80;

const INDENT: &str = "  ";

/// `value` as a JSON5 file's text, ending with a newline.
pub fn to_json5(value: &Json) -> String {
    let mut out = String::new();
    write_value(&mut out, value, 0, 0, true);
    out.push('\n');
    out
}

/// `value` on one line, as it would be inline in a file.
pub fn inline(value: &Json) -> String {
    let mut out = String::new();
    write_inline(&mut out, value);
    out
}

/// Writes `value` at `depth`, starting `column` characters into its line
/// and followed by `after` more (a comma). The file's outermost object is
/// always broken over lines (`root`).
fn write_value(out: &mut String, value: &Json, depth: usize, column: usize, root: bool) {
    let flat = inline(value);
    let empty = matches!(value, Json::Array(items) if items.is_empty())
        || matches!(value, Json::Object(members) if members.is_empty());
    let fits = column + flat.len() < WIDTH && !flat.contains('\n');
    if empty || (fits && !root) || !matches!(value, Json::Array(_) | Json::Object(_)) {
        out.push_str(&flat);
        return;
    }
    let indent = INDENT.repeat(depth + 1);
    match value {
        Json::Array(items) => {
            out.push('[');
            for item in items {
                out.push('\n');
                out.push_str(&indent);
                write_value(out, item, depth + 1, indent.len(), false);
                out.push(',');
            }
        }
        Json::Object(members) => {
            out.push('{');
            for (key, member) in members {
                out.push('\n');
                out.push_str(&indent);
                let key = key_text(key);
                out.push_str(&key);
                out.push_str(": ");
                write_value(out, member, depth + 1, indent.len() + key.len() + 2, false);
                out.push(',');
            }
        }
        _ => unreachable!(),
    }
    out.push('\n');
    out.push_str(&INDENT.repeat(depth));
    out.push(if matches!(value, Json::Array(_)) {
        ']'
    } else {
        '}'
    });
}

fn write_inline(out: &mut String, value: &Json) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(n) => out.push_str(&number_text(*n)),
        Json::String(text) => out.push_str(&string_text(text)),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_inline(out, item);
            }
            out.push(']');
        }
        Json::Object(members) if members.is_empty() => out.push_str("{}"),
        Json::Object(members) => {
            out.push_str("{ ");
            for (i, (key, member)) in members.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&key_text(key));
                out.push_str(": ");
                write_inline(out, member);
            }
            out.push_str(" }");
        }
    }
}

fn number_text(n: Number) -> String {
    match n {
        Number::Int(n) => n.to_string(),
        Number::Float(n) if n.is_nan() => "NaN".into(),
        Number::Float(n) if n.is_infinite() => {
            if n > 0.0 { "Infinity" } else { "-Infinity" }.into()
        }
        // Debug writes the shortest text that reads back as the same
        // number, and keeps a `.0` on whole ones, so they stay floats.
        Number::Float(n) => format!("{n:?}"),
    }
}

/// A key, bare if it's an identifier.
fn key_text(key: &str) -> String {
    let mut chars = key.chars();
    let identifier = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if identifier {
        key.to_string()
    } else {
        string_text(key)
    }
}

fn string_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::*;

    #[test]
    fn short_values_stay_on_their_line() {
        let value = Json::parse(
            r##"{ name: "Birch", palette: ["#8a7650", "#bca676"], layers: [{ image: "leaves", material: "$wood" }], "odd key": 1.0, empty: {} }"##,
        )
        .unwrap();
        assert_eq!(
            to_json5(&value),
            r##"{
  name: "Birch",
  palette: ["#8a7650", "#bca676"],
  layers: [{ image: "leaves", material: "$wood" }],
  "odd key": 1.0,
  empty: {},
}
"##
        );
    }

    #[test]
    fn long_values_break_over_lines() {
        let words: Vec<Json> = (0..12)
            .map(|i| Json::String(format!("value number {i}")))
            .collect();
        let value = Json::Object(vec![(
            "list".into(),
            Json::Object(vec![("words".into(), Json::Array(words))]),
        )]);
        let text = to_json5(&value);
        assert!(text.lines().all(|line| line.len() <= WIDTH), "{text}");
        assert!(
            text.contains("  list: {\n    words: [\n      \"value number 0\",\n"),
            "{text}"
        );
        assert_eq!(Json::parse(&text).unwrap(), value);
    }

    #[test]
    fn strings_escape_what_they_must() {
        let value = Json::String("a \"quote\" \\ and\na line".into());
        assert_eq!(Json::parse(&inline(&value)).unwrap(), value);
    }

    /// Keys that aren't names, control characters and numbers that aren't
    /// finite read back as they were written.
    #[test]
    fn awkward_values_read_back() {
        let mut members = Vec::new();
        for key in ["1x", "a-b", "", "with space", "ok"] {
            members.push((
                key.to_string(),
                Json::String(format!("\u{1}{key}\u{2028}\t")),
            ));
        }
        members.push(("inf".into(), Json::Number(Number::Float(f64::INFINITY))));
        members.push(("neg".into(), Json::Number(Number::Float(f64::NEG_INFINITY))));
        let value = Json::Object(members);
        for written in [inline(&value), to_json5(&value)] {
            assert_eq!(Json::parse(&written).unwrap(), value, "{written}");
        }
        let nan = to_json5(&Json::Number(Number::Float(f64::NAN)));
        match Json::parse(&nan).unwrap() {
            Json::Number(Number::Float(n)) => assert!(n.is_nan(), "{nan}"),
            other => panic!("{nan} read as {other:?}"),
        }
    }

    /// Lines stay within the width, nesting included.
    #[test]
    fn nested_values_keep_to_the_width() {
        let leaf = |n: usize| Json::String("x".repeat(n));
        let mut value = Json::Array((0..6).map(|i| leaf(10 + i)).collect());
        for depth in 0..5 {
            value = Json::Object(vec![
                (format!("level{depth}"), value),
                ("next".into(), leaf(20)),
            ]);
        }
        let written = to_json5(&value);
        for line in written.lines() {
            assert!(line.chars().count() <= WIDTH, "{line:?} in\n{written}");
        }
        assert_eq!(Json::parse(&written).unwrap(), value);
    }

    /// Every JSON5 file under `assets/` reads back as the same value once
    /// written, so saving a file changes only its comments and layout.
    #[test]
    fn every_asset_file_survives_writing() {
        let mut checked = 0;
        visit(&defaria_core::content::assets_dir(), &mut |path| {
            let text = fs::read_to_string(path).unwrap();
            let value = Json::parse(&text).unwrap();
            let written = to_json5(&value);
            assert_eq!(
                Json::parse(&written).unwrap(),
                value,
                "{}:\n{written}",
                path.display()
            );
            checked += 1;
        });
        assert!(checked > 100, "only {checked} files");
    }

    fn visit(folder: &Path, each: &mut impl FnMut(&Path)) {
        for entry in fs::read_dir(folder).unwrap().filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, each);
            } else if path.extension().is_some_and(|e| e == "json5") {
                each(&path);
            }
        }
    }
}
