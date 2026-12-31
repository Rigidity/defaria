//! A check that Rust doesn't know what's in a mod (see "Schema, then
//! script, then engine" in `AGENTS.md`). It reads the engine's source as
//! text, leaving out comments and tests, and looks for two things in its
//! strings:
//!
//! - **An id** (`defaria:stone`) of either of the repo's mods, the base
//!   game or the test mods. There's never a reason for one.
//! - **A bare name** that's one of those mods' tags, tool kinds or stats,
//!   which aren't qualified with a mod, so Rust could tell content apart by
//!   one. The engine has words of its own that mods use (`hand`,
//!   `throughput`): those are in [`ENGINE_WORDS`].
//!
//! Bare names of blocks, items and the like aren't looked for: content is
//! looked up by id, but in what a player types into a command, and there
//! are so many that naming a new block would often set this off. Nor are
//! bare names in attributes, which are mostly fields' and functions'. And
//! this can't find a number, a look or words that a mod should decide;
//! reviews do.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use defaria_core::content::{self, Content};

/// Words the engine gives a meaning to that are also tags, tool kinds or
/// stats of a mod here, and why each is the engine's.
///
/// A word belongs here if it means the same whatever mods are loaded, and
/// `docs/modding.md` tells modders so (or it isn't about content at all).
const ENGINE_WORDS: &[(&str, &str)] = &[
    (
        "hand",
        "the recipe tag of what players make by hand, and the tool kind of no tool",
    ),
    (
        "soil",
        "the ground layer under a planet's surface in GroundDef",
    ),
    (
        "cell_capacity",
        "portable storage in joules for a unique item",
    ),
    (
        "charge_warning",
        "remaining fraction at which to warn about portable power",
    ),
    ("work_watts", "power drawn during a successful tool hit"),
    ("lift_watts", "power drawn by a wearable during thrust"),
    ("lift_acceleration", "vertical acceleration before gravity"),
    ("lift_speed", "maximum powered ascent speed"),
    ("landing_speed", "maximum descent speed after depletion"),
    ("rock", "the deeper ground layer in GroundDef"),
    ("color", "a field of definitions, such as a sky's"),
    (
        "throughput",
        "how much a conduit carries, as its material says",
    ),
    (
        "tool_damage",
        "a tool's states' numbers, baked from its `tool`",
    ),
    (
        "tool_interval",
        "a tool's seconds between hits, baked from its `tool`",
    ),
    (
        "tool_level",
        "a tool's states' numbers, baked from its `tool`",
    ),
    (
        "tool_durability",
        "a tool's states' numbers, baked from its `tool`",
    ),
    (
        "tool_heating",
        "a tool's states' numbers, baked from its `tool`",
    ),
    (
        "tool_cooling",
        "a tool's states' numbers, baked from its `tool`",
    ),
    (
        "max_temperature",
        "a conduit's own number, averaged from its materials' stat of the same name unless it \
         says",
    ),
];

const RULE: &str = "Rust doesn't name what mods define (\"Schema, then script, then engine\" in \
                    AGENTS.md).";

const ID_HELP: &str = "Have the definition that needs it name it, in a schema field, or do it in \
                       a script. An example in a message or a doc can use a made-up mod: \
                       `mymod:gear`.";

const NAME_HELP: &str = "If the code tells a mod's content apart by the name, make it a field of \
                         the definition it's about (as a tree's `felling` names its `tool`). If \
                         it's the engine's own word, which only happens to match, add it to \
                         ENGINE_WORDS in src/engine_names.rs with the reason: that's all to do \
                         when a mod's new tag, tool kind or stat set this off.";

#[test]
fn rust_names_nothing_a_mod_defines() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let strings = engine_strings(root);
    assert!(strings.len() > 1000, "only {} strings", strings.len());
    let base = Content::load(content::MODS_DIR);
    assert!(base.errors.is_empty(), "{:#?}", base.errors);
    let mods = [&base, content::fixture()];

    let mut wrong = Vec::new();
    let ids: Vec<&str> = (mods.iter())
        .flat_map(|content| content.mods.iter().map(|m| m.id.as_str()))
        .collect();
    assert!(ids.contains(&"defaria") && ids.contains(&"fixture"));
    for string in &strings {
        if names_an_id(&string.text, &ids) {
            wrong.push(format!("{string} has a mod's id in it. {ID_HELP}"));
        }
    }
    let shaders = files(&root.join("assets/shaders"), &["wesl", "wgsl"]);
    assert!(!shaders.is_empty());
    for path in shaders {
        for (line, text) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            let code = text.split("//").next().unwrap_or_default();
            if names_an_id(code, &ids) {
                let path = path.display();
                wrong.push(format!("{path}:{} has a mod's id. {ID_HELP}", line + 1));
            }
        }
    }

    let names = names(&mods);
    for string in strings.iter().filter(|string| !string.in_attribute) {
        if let Some(what) = named(&string.text, &names) {
            wrong.push(format!("{string} is {what} of a mod. {NAME_HELP}"));
        }
    }
    for (word, _) in ENGINE_WORDS {
        if !strings.iter().any(|string| string.text == *word) {
            wrong.push(format!(
                "ENGINE_WORDS in src/engine_names.rs lists `{word}`, which the engine no longer \
                 says: take it off."
            ));
        }
    }
    assert!(wrong.is_empty(), "{RULE}\n\n{}\n", wrong.join("\n\n"));
}

/// What of a mod's `text` is the bare name of, or the matcher (`#tag`), if
/// it isn't the engine's own word.
fn named(text: &str, names: &BTreeMap<String, &'static str>) -> Option<&'static str> {
    let name = text.strip_prefix('#').unwrap_or(text);
    // GroundDef's fields are engine words, but never tag matchers.
    let own =
        !matches!(text, "#soil" | "#rock") && ENGINE_WORDS.iter().any(|(word, _)| *word == name);
    names.get(name).copied().filter(|_| !own)
}

/// The tags, tool kinds and stats (players' too) of these mods, and what
/// each is.
fn names(mods: &[&Content]) -> BTreeMap<String, &'static str> {
    let mut names = BTreeMap::new();
    for content in mods {
        let mut add = |what, found: &mut dyn Iterator<Item = &String>| {
            for name in found {
                names.entry(name.clone()).or_insert(what);
            }
        };
        for material in content.materials.values() {
            add("a tag", &mut material.tags.iter());
            add("a stat", &mut material.stats.keys());
        }
        for block in &content.blocks {
            add("a tag", &mut block.tags.iter());
        }
        for state in &content.states {
            add("a stat", &mut state.stats.keys());
            add("a tool kind", &mut state.tool.iter().map(|tool| &tool.kind));
        }
        for item in &content.items {
            add("a tag", &mut item.tags.iter());
            add("a tool kind", &mut item.tool.iter().flat_map(|t| &t.kinds));
        }
        for item in &content.item_states {
            add("a stat", &mut item.stats.keys());
        }
        for stat in &content.stats {
            let name = stat.id.split(':').next_back().unwrap().to_owned();
            add("a stat", &mut [name].iter());
        }
        for recipe in &content.recipes {
            add("a recipe tag", &mut recipe.tags.iter());
        }
    }
    names
}

/// Whether `text` has an id of one of the mods `ids` in it, or starts to
/// build one (`defaria:{name}`).
fn names_an_id(text: &str, ids: &[&str]) -> bool {
    ids.iter().any(|id| {
        text.match_indices(id).any(|(at, _)| {
            // What's before it, but for the letter of an escape (`\n`).
            let mut before = text[..at].chars().rev();
            let before = before.next().filter(|_| before.next() != Some('\\'));
            let mut after = text[at + id.len()..].chars();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                && after.next() == Some(':')
                && (after.next()).is_some_and(|c| c.is_ascii_lowercase() || "_{".contains(c))
        })
    })
}

/// A string in the engine's source.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    path: PathBuf,
    line: usize,
    /// As written, escapes and all.
    text: String,
    /// In an attribute, where a string names a field or a function rather
    /// than anything in a mod.
    in_attribute: bool,
}

impl std::fmt::Display for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}:{}: {:?}", self.path.display(), self.line, self.text)
    }
}

/// Every string in the engine's Rust under `root`, but those in tests.
fn engine_strings(root: &Path) -> Vec<Found> {
    let mut folders = vec![root.join("src")];
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let source = entry.unwrap().path().join("src");
        // Not a stray file, or a folder another branch left.
        if source.is_dir() {
            folders.push(source);
        }
    }
    let mut found = Vec::new();
    let mut tests = BTreeSet::new();
    for path in folders.iter().flat_map(|folder| files(folder, &["rs"])) {
        let (strings, test_modules) = read(&fs::read_to_string(&path).unwrap());
        // Where the file's modules are: beside a crate's root or a `mod.rs`,
        // and otherwise in the folder named after the file.
        let roots = ["src/lib.rs", "src/main.rs", "mod.rs"];
        let folder = if roots.iter().any(|root| path.ends_with(root)) {
            path.parent().unwrap().to_owned()
        } else {
            path.with_extension("")
        };
        tests.extend(test_modules.iter().map(|module| folder.join(module)));
        found.extend(strings.into_iter().map(|string| Found {
            path: path.clone(),
            ..string
        }));
    }
    found.retain(|string| {
        let module = string.path.with_extension("");
        !(module.ancestors()).any(|folder| tests.contains(folder))
    });
    for string in &mut found {
        string.path = string.path.strip_prefix(root).unwrap().to_owned();
    }
    found
}

/// The files in `folder` and those in it with one of these extensions,
/// in order.
fn files(folder: &Path, extensions: &[&str]) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(folder)
        .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    let mut found = Vec::new();
    for path in paths {
        if path.is_dir() {
            found.extend(files(&path, extensions));
        } else if (path.extension()).is_some_and(|e| extensions.iter().any(|x| e == *x)) {
            found.push(path);
        }
    }
    found
}

/// A piece of Rust: only as much of the language as finding its strings,
/// and which of them are in tests, takes.
#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Mark(char),
}

/// The strings in `source` outside its tests, and the modules it declares
/// for tests only (`#[cfg(test)] mod tests;`).
fn read(source: &str) -> (Vec<Found>, Vec<String>) {
    let tokens = tokens(source);
    let mark = |i: usize, c| matches!(tokens.get(i), Some((_, Token::Mark(m))) if *m == c);
    let word = |i: usize| match tokens.get(i) {
        Some((_, Token::Word(word))) => word.as_str(),
        _ => "",
    };
    let mut strings = Vec::new();
    let mut test_modules = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let inner = mark(i, '#') && mark(i + 1, '!');
        let open = i + 1 + usize::from(inner);
        if mark(i, '#') && mark(open, '[') {
            let end = closing(&tokens, open);
            if !for_tests(&tokens[open..end]) {
                strings.extend(tokens[open..end].iter().filter_map(|t| found(t, true)));
                i = end;
                continue;
            }
            if inner {
                return (Vec::new(), Vec::new());
            }
            // The attributes after it are the same item's.
            i = end;
            while mark(i, '#') && mark(i + 1, '[') {
                i = closing(&tokens, i + 1);
            }
            let start = i;
            i = item_end(&tokens, start);
            if let Some(at) = (start..i).find(|&at| word(at) == "mod")
                && mark(at + 2, ';')
            {
                test_modules.push(word(at + 1).to_owned());
            }
            continue;
        }
        strings.extend(found(&tokens[i], false));
        i += 1;
    }
    (strings, test_modules)
}

fn found((line, token): &(usize, Token), in_attribute: bool) -> Option<Found> {
    let Token::Text(text) = token else {
        return None;
    };
    Some(Found {
        path: PathBuf::new(),
        line: *line,
        text: text.clone(),
        in_attribute,
    })
}

/// Whether an attribute (from its `[`) keeps what it's on for tests.
fn for_tests(attribute: &[(usize, Token)]) -> bool {
    let has = |name: &str| {
        (attribute.iter()).any(|(_, token)| matches!(token, Token::Word(word) if word == name))
    };
    matches!(&attribute[1].1, Token::Word(word) if word == "cfg") && has("test") && !has("not")
}

/// Just past the bracket that closes the one at `open`.
fn closing(tokens: &[(usize, Token)], open: usize) -> usize {
    let mut depth = 0;
    for (i, (_, token)) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Mark('(' | '[' | '{') => depth += 1,
            Token::Mark(')' | ']' | '}') => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return i + 1;
        }
    }
    tokens.len()
}

/// Just past the item, field, variant or statement starting at `start`: at
/// its `;`, its braces, or (for what isn't an item, whose generics may
/// have them) its comma.
fn item_end(tokens: &[(usize, Token)], start: usize) -> usize {
    const ITEMS: [&str; 12] = [
        "fn", "mod", "use", "impl", "struct", "enum", "const", "static", "type", "trait", "unsafe",
        "async",
    ];
    // Past `pub` and `pub(crate)`.
    let mut i = start;
    if matches!(tokens.get(i), Some((_, Token::Word(word))) if word == "pub") {
        i += 1;
        if matches!(tokens.get(i), Some((_, Token::Mark('(')))) {
            i = closing(tokens, i);
        }
    }
    let item = matches!(tokens.get(i), Some((_, Token::Word(w))) if ITEMS.contains(&w.as_str()));
    while let Some((_, token)) = tokens.get(i) {
        match token {
            Token::Mark('{') => return closing(tokens, i),
            Token::Mark('(' | '[') => i = closing(tokens, i),
            Token::Mark(';') => return i + 1,
            Token::Mark(',') if !item => return i + 1,
            // The end of what it's the last field or argument of.
            Token::Mark(')' | ']' | '}') => return i,
            _ => i += 1,
        }
    }
    i
}

/// `source` as tokens, each with its line, comments left out.
fn tokens(source: &str) -> Vec<(usize, Token)> {
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let mut tokens = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        let (start, started) = (i, line);
        match at(i) {
            '/' if at(i + 1) == '/' => {
                while i < chars.len() && at(i) != '\n' {
                    i += 1;
                }
            }
            '/' if at(i + 1) == '*' => {
                let mut depth = 0;
                while i < chars.len() {
                    match (at(i), at(i + 1)) {
                        ('/', '*') => (depth, i) = (depth + 1, i + 2),
                        ('*', '/') => (depth, i) = (depth - 1, i + 2),
                        _ => i += 1,
                    }
                    if depth == 0 {
                        break;
                    }
                }
            }
            '"' => {
                i += 1;
                while i < chars.len() && at(i) != '"' {
                    i += if at(i) == '\\' { 2 } else { 1 };
                }
                let end = i.min(chars.len());
                tokens.push((started, Token::Text(chars[start + 1..end].iter().collect())));
                i += 1;
            }
            // A character, or else a lifetime, whose name is left as a word.
            '\'' if at(i + 1) == '\\' => {
                i += 3;
                while i < chars.len() && at(i) != '\'' {
                    i += 1;
                }
                i += 1;
            }
            '\'' => i += if at(i + 2) == '\'' { 3 } else { 1 },
            c if c.is_alphanumeric() || c == '_' => {
                while at(i).is_alphanumeric() || at(i) == '_' {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let mut quote = i;
                while at(quote) == '#' {
                    quote += 1;
                }
                if matches!(word.as_str(), "r" | "br" | "cr") && at(quote) == '"' {
                    let hashes = quote - i;
                    let ends = |i: usize| at(i) == '"' && (1..=hashes).all(|n| at(i + n) == '#');
                    let end = (quote + 1..chars.len()).find(|&i| ends(i));
                    let end = end.unwrap_or(chars.len());
                    let text = chars[quote + 1..end].iter().collect();
                    tokens.push((started, Token::Text(text)));
                    i = end + 1 + hashes;
                } else {
                    tokens.push((started, Token::Word(word)));
                }
            }
            c => {
                if !c.is_whitespace() {
                    tokens.push((started, Token::Mark(c)));
                }
                i += 1;
            }
        }
        i = i.min(chars.len());
        line += chars[start..i].iter().filter(|&&c| c == '\n').count();
    }
    tokens
}

/// The strings [`read`] finds in `source`, with their lines.
fn found_in(source: &str) -> Vec<(usize, String)> {
    let strings = read(source).0.into_iter();
    strings.map(|string| (string.line, string.text)).collect()
}

#[test]
fn strings_are_found_but_not_in_comments_or_characters() {
    let source = r###"
// "comment"
/* "block /* "nested" */ comment" */
fn f<'a>(x: &'a str) -> char {
    let quote = '"'; let escaped = '\''; let slash = '\\';
    g("one \" two", b"bytes", r"raw\", r#"a "raw" one"#);
    let r#type = "last";
    '\u{1F600}'
}
const TWO: &str = "line \
    two";
const AFTER: &str = "after";
"###;
    let found = found_in(source);
    let texts: Vec<_> = found.iter().map(|(_, text)| text.as_str()).collect();
    let expected = [r#"one \" two"#, "bytes", r"raw\", r#"a "raw" one"#, "last"];
    assert_eq!(texts[..5], expected);
    assert_eq!(texts[6..], ["after"]);
    let lines: Vec<_> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [6, 6, 6, 6, 7, 10, 12]);
}

#[test]
fn strings_only_tests_have_are_left_out() {
    let source = r##"
#[cfg(test)]
use a::{b, c};
#[cfg(any(test, feature = "test-support"))]
#[allow(dead_code)]
pub(crate) fn helper<A, B>(a: [u8; 2]) -> &'static str { if a { "1" } else { "2" } }
struct S {
    #[cfg(test)]
    field: [u8; 3],
    #[serde(rename = "renamed")]
    kept: u8,
    #[cfg(test)]
    last: u8
}
#[cfg(not(test))]
const LIVE: &str = "live";
#[cfg(test)]
mod tests {
    fn f() { g("3"); }
}
#[cfg(test)]
pub mod more;
mod shipped;
const END: &str = "end";
"##;
    let (strings, modules) = read(source);
    let found: Vec<_> = (strings.iter())
        .map(|string| (string.text.as_str(), string.in_attribute))
        .collect();
    assert_eq!(found, [("renamed", true), ("live", false), ("end", false)]);
    assert_eq!(modules, ["more"]);
    assert!(read("#![cfg(test)]\nconst A: &str = \"a\";").0.is_empty());
}

#[test]
fn bare_tags_tool_kinds_and_stats_are_a_mods_unless_the_engines() {
    let names = names(&[content::fixture()]);
    // A material's and a block's tag, a matcher's, a tool kind,
    // a stat of a material's and one of players', and a recipe's tag.
    let mods = [
        "metal",
        "#rock",
        "#soil",
        "#wood",
        "cuttable",
        "axe",
        "conductivity",
        "hunger",
        "smelting",
    ];
    for name in mods {
        assert!(named(name, &names).is_some(), "{name}");
    }
    for name in [
        "hand",
        "#hand",
        "rock",
        "soil",
        "tool_damage",
        "an axe",
        "nothing_has_this",
    ] {
        assert_eq!(named(name, &names), None, "{name}");
    }
}

#[test]
fn ids_are_told_from_paths_and_prose() {
    let ids = ["defaria", "fixture"];
    for text in [
        "defaria:stone",
        "a `fixture:log[axis=y]`",
        "defaria:{name}",
        "slab(defaria:stone)",
        r"one of:\ndefaria:stone",
    ] {
        assert!(names_an_id(text, &ids), "{text}");
    }
    for text in [
        "defaria::content",
        "mods/defaria/images",
        "defaria: no such file",
        "mydefaria:stone",
        "mymod:stone",
        "defaria",
    ] {
        assert!(!names_an_id(text, &ids), "{text}");
    }
}
