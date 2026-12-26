//! Splice a form edit into the text the user wrote. The JSON5 reader has
//! already checked the syntax. We need only find token boundaries, so we
//! can reuse the literal spelling and all the space between tokens.

use json5::char::is_json5_whitespace as space;

use crate::value::{Json, Step};

/// Which row was moved or deleted matters even for identical values.
/// A missing destination means deletion.
#[derive(Debug)]
pub struct RowEdit {
    pub list: Vec<Step>,
    pub from: usize,
    pub to: Option<usize>,
}

pub fn patch(
    source: &str,
    old: &Json,
    new: &Json,
    row: Option<&RowEdit>,
) -> Result<String, String> {
    let mut input = Cursor(source);
    let mut out = input.space().to_owned();
    let body = input.value();
    render(
        &mut out,
        body,
        old,
        new,
        row.map(|edit| (edit, edit.list.as_slice())),
    )?;
    out.push_str(input.0);
    // Never fall back to reformatting the file on a mismatch.
    if Json::parse(&out).as_ref() != Ok(new) {
        return Err("Couldn't preserve this file's layout. Edit it in the JSON5 tab.".into());
    }
    Ok(out)
}

const EOL: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];

fn horizontal(c: char) -> bool {
    space(c) && !EOL.contains(&c)
}

struct Cursor<'a>(&'a str);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> &'a str {
        let (token, rest) = self.0.split_at(n);
        self.0 = rest;
        token
    }

    fn comment(&mut self) -> Option<&'a str> {
        if self.0.starts_with("//") {
            Some(self.take(self.0.find(EOL).unwrap_or(self.0.len())))
        } else {
            let body = self.0.strip_prefix("/*")?;
            Some(self.take(body.find("*/")? + 4))
        }
    }

    fn space(&mut self) -> &'a str {
        let start = self.0;
        loop {
            self.0 = self.0.trim_start_matches(space);
            if self.comment().is_none() {
                return &start[..start.len() - self.0.len()];
            }
        }
    }

    fn token(&mut self) -> &'a str {
        let mut chars = self.0.char_indices();
        let Some((_, first)) = chars.next() else {
            return "";
        };
        match first {
            '"' | '\'' => {
                while let Some((i, c)) = chars.next() {
                    if c == first {
                        return self.take(i + 1);
                    }
                    if c == '\\' {
                        chars.next();
                    }
                }
                self.take(self.0.len())
            }
            '{' | '}' | '[' | ']' | ':' | ',' => self.take(1),
            _ => self.take(
                chars
                    .find(|(_, c)| space(*c) || ":,]}/".contains(*c))
                    .map_or(self.0.len(), |(i, _)| i),
            ),
        }
    }

    fn value(&mut self) -> &'a str {
        let start = self.0;
        let mut depth = 0;
        loop {
            match self.token() {
                "{" | "[" => depth += 1,
                "}" | "]" => depth -= 1,
                _ => {}
            }
            if depth <= 0 || self.0.is_empty() {
                return &start[..start.len() - self.0.len()];
            }
            self.space();
        }
    }
}

// Comments before the key and following it on the same line travel with
// the entry. A comma belongs to its position, including a trailing comma.
struct Entry<'a> {
    lead: &'a str,
    key: &'a str,
    colon: &'a str,
    body: &'a str,
    before_comma: &'a str,
    comma: bool,
    trail: &'a str,
}

fn entries(mut input: Cursor<'_>, object: bool) -> (Vec<Entry<'_>>, &str) {
    let mut entries = Vec::new();
    loop {
        let lead = input.space();
        if input.0.is_empty() {
            return (entries, lead);
        }
        let (key, colon) = if object {
            let key = input.token();
            let start = input.0;
            input.space();
            input.token();
            input.space();
            (key, &start[..start.len() - input.0.len()])
        } else {
            ("", "")
        };
        let body = input.value();
        let mut rest = Cursor(input.0);
        rest.space();
        let comma = rest.0.starts_with(',');
        let before_comma = if comma {
            let gap = input.space();
            input.take(1);
            gap
        } else {
            ""
        };
        // After a comma, a block note on the next value's line leads
        // that value. At the end of a line it belongs to this one.
        let start = input.0;
        let mut inline = Cursor(start.trim_start_matches(horizontal));
        let mut notes = start;
        while inline.0.starts_with("/*") && inline.comment().is_some() {
            notes = inline.0;
            inline.0 = inline.0.trim_start_matches(horizontal);
        }
        let line_comment = inline.0.starts_with("//");
        if line_comment {
            inline.comment();
            input = inline;
        } else if inline.0.is_empty() || inline.0.starts_with(EOL) {
            input.0 = notes;
        }
        let trail = &start[..start.len() - input.0.len()];
        // Insert a new comma after a final block note, before any //.
        let (before_comma, trail) = if comma {
            (before_comma, trail)
        } else {
            trail.split_at(trail.len().min(start.len() - notes.len()))
        };
        entries.push(Entry {
            lead,
            key,
            colon,
            body,
            before_comma,
            comma,
            trail,
        });
    }
}

// Keep even comments inside a removed subtree or a value changing form.
fn keep_comments(out: &mut String, text: &str, newline: &str) {
    let mut input = Cursor(text);
    while !input.0.is_empty() {
        let start = input.0;
        input.0 = input.0.trim_start_matches(space);
        if let Some(comment) = input.comment() {
            let gap = &start[..start.len() - input.0.len() - comment.len()];
            out.push_str(gap);
            out.push_str(comment);
            if comment.starts_with("//") {
                out.push_str(newline);
            }
        } else {
            input.token();
        }
    }
}

type Member<'a> = (Option<&'a str>, &'a Json);

fn members(value: &Json) -> Vec<Member<'_>> {
    match value {
        Json::Object(fields) => fields.iter().map(|(k, v)| (Some(k.as_str()), v)).collect(),
        Json::Array(items) => items.iter().map(|v| (None, v)).collect(),
        _ => unreachable!(),
    }
}

fn render(
    out: &mut String,
    text: &str,
    old: &Json,
    new: &Json,
    row: Option<(&RowEdit, &[Step])>,
) -> Result<(), String> {
    if old == new && row.is_none() {
        out.push_str(text);
        return Ok(());
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let object = match (old, new) {
        (Json::Object(_), Json::Object(_)) => true,
        (Json::Array(_), Json::Array(_)) => false,
        _ => {
            keep_comments(out, text, newline);
            out.push_str(&super::inline(new));
            return Ok(());
        }
    };
    let body = text
        .get(1..text.len().saturating_sub(1))
        .ok_or("Expected a collection")?;
    let (parts, end) = entries(Cursor(body), object);
    let before = members(old);
    let after = members(new);
    if parts.len() != before.len() {
        return Err("Check for duplicate keys in the JSON5 tab before editing.".into());
    }
    let mut order: Vec<_> = (0..before.len()).collect();
    if let Some((edit, _)) = row.filter(|(_, path)| path.is_empty()) {
        if edit.from >= order.len() || edit.to.is_some_and(|to| to >= order.len()) {
            return Err("The list changed during the edit".into());
        }
        if let Some(to) = edit.to {
            order.swap(edit.from, to);
        } else {
            order.remove(edit.from);
        }
    }
    let mut used = vec![false; before.len()];
    let indices: Vec<_> = after
        .iter()
        .enumerate()
        .map(|(i, (key, _))| {
            let index = if object {
                before.iter().position(|(k, _)| k == key).or_else(|| {
                    (i < before.len() && !after.iter().any(|(k, _)| *k == before[i].0)).then_some(i)
                })
            } else {
                order.get(i).copied()
            };
            if let Some(j) = index {
                used[j] = true;
            }
            index
        })
        .collect();
    out.push(if object { '{' } else { '[' });
    let trailing = parts.last().is_some_and(|p| p.comma);
    let indent = parts
        .iter()
        .rev()
        .map(|p| p.lead)
        .find(|s| s.contains(EOL))
        .and_then(|s| s.rsplit(EOL).next())
        .filter(|s| s.trim().is_empty());
    let mut removed = parts
        .iter()
        .enumerate()
        .filter(|(i, _)| !used[*i])
        .peekable();
    // Keep an end-of-line note on a line of its own even after a move.
    let mut line_comment = false;
    for i in 0..=after.len() {
        while let Some(&(j, p)) = removed.peek() {
            if i < after.len() && indices[i].is_none_or(|k| k < j) {
                break;
            }
            if line_comment {
                out.push_str(newline);
                line_comment = false;
            }
            let start = out.len();
            for fragment in [p.lead, p.colon, p.body, p.before_comma, p.trail] {
                keep_comments(out, fragment, newline);
            }
            // The following entry often supplies its own newline.
            if out[start..].ends_with(newline) {
                out.truncate(out.len() - newline.len());
                line_comment = true;
            }
            removed.next();
        }
        // An inline row can move behind a line comment, or the row with
        // the comment can become the last on an otherwise compact line.
        if line_comment
            && !indices
                .get(i)
                .and_then(|j| *j)
                .map_or(end, |j| parts[j].lead)
                .trim_start_matches(horizontal)
                .starts_with(EOL)
        {
            out.push_str(newline);
        }
        line_comment = false;
        let Some(&(key, value)) = after.get(i) else {
            break;
        };
        let comma = i + 1 < after.len() || trailing;
        if let Some(j) = indices[i] {
            let p = &parts[j];
            // Keep a note at the very start of a list from becoming
            // the preceding row's trailing comment on a later move.
            if i > 0
                && j == 0
                && p.lead.contains(EOL)
                && p.lead.trim_start_matches(horizontal).starts_with('/')
            {
                out.push_str(newline);
            }
            // The first row of an inline list has no separator. When it
            // moves, borrow the space from the destination position.
            if i != j
                && (i == 0 || j == 0)
                && i < parts.len()
                && !p.lead.contains(EOL)
                && !parts[i].lead.contains(EOL)
            {
                let gap = parts[i].lead;
                out.push_str(&gap[..gap.len() - gap.trim_start_matches(space).len()]);
                out.push_str(p.lead.trim_start_matches(space));
            } else {
                out.push_str(p.lead);
            }
            if key == before[j].0 {
                out.push_str(p.key);
            } else if let Some(key) = key {
                out.push_str(&super::key_text(key));
            }
            out.push_str(p.colon);
            let nested = row.and_then(|(edit, path)| {
                let (step, rest) = path.split_first()?;
                let here = match step {
                    Step::Key(name) => key == Some(name),
                    Step::Index(index) => *index == j,
                };
                here.then_some((edit, rest))
            });
            render(out, p.body, before[j].1, value, nested)?;
            out.push_str(p.before_comma);
            if comma {
                out.push(',');
            }
            out.push_str(p.trail);
            line_comment = !p.trail.is_empty() && (i + 1 < after.len() || j + 1 != parts.len());
        } else {
            if let Some(indent) = indent {
                out.push_str(newline);
                out.push_str(indent);
            } else if end.contains(EOL) {
                out.push_str(newline);
                let line = end.rsplit(EOL).next().unwrap_or_default();
                out.push_str(&line[..line.len() - line.trim_start_matches(space).len()]);
                out.push_str(super::INDENT);
            } else if i > 0 || object {
                out.push(' ');
            }
            if let Some(key) = key {
                out.push_str(&super::key_text(key));
                out.push_str(": ");
            }
            out.push_str(&super::inline(value));
            if comma {
                out.push(',');
            }
        }
    }
    if parts.is_empty() && object && end.is_empty() && !after.is_empty() {
        out.push(' ');
    }
    out.push_str(end);
    out.push(if object { '}' } else { ']' });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &str, new: &str, row: Option<RowEdit>) -> String {
        patch(
            text,
            &Json::parse(text).unwrap(),
            &Json::parse(new).unwrap(),
            row.as_ref(),
        )
        .unwrap()
    }

    #[test]
    fn only_edited_tokens_change() {
        let source = "\u{feff}/*before*/{\r\n\t'old' /*k*/ : /*v*/ 0x10,\r\n\tlist: ['\\'//', '/*', 1e-3,],\r\n}\r\n// end";
        let result = edit(
            source,
            r#"{ next:16, list:["'//","/*",2], extra:true }"#,
            None,
        );
        assert_eq!(
            result,
            source
                .replace("'old'", "next")
                .replace("1e-3", "2")
                .replace("\r\n}", "\r\n\textra: true,\r\n}")
        );
        let reordered = edit(
            &result,
            r#"{extra:true, next:16, list:["'//","/*",2,4]}"#,
            None,
        );
        assert!(reordered.contains("\textra: true,\r\n\tnext /*k*/ : /*v*/ 0x10,"));
        assert!(reordered.contains("2, 4,]"));
    }

    #[test]
    fn unrelated_json5_numbers_keep_their_spelling() {
        assert_eq!(
            edit(
                "{a:NaN,b:-0.0,c:+Infinity,d:1}",
                "{a:NaN,b:0.0,c:Infinity,d:2}",
                None
            ),
            "{a:NaN,b:0.0,c:+Infinity,d:2}"
        );
    }

    #[test]
    fn block_notes_follow_rows_and_are_never_copied_as_indent() {
        let row = RowEdit {
            list: vec![],
            from: 1,
            to: Some(0),
        };
        assert_eq!(
            edit("[1, 2 /* two */]", "[2,1]", Some(row)),
            "[2 /* two */, 1]"
        );
        assert_eq!(edit("[1 /* one */]", "[1,2]", None), "[1 /* one */, 2]");
        for source in ["[\n  /* note */ ]", "[\n /* multi\n line */]"] {
            let result = edit(source, "[1]", None);
            assert_eq!(result.matches("/*").count(), 1, "{result}");
        }
    }

    #[test]
    fn block_notes_after_commas_follow_the_row_on_their_line() {
        let swap = || {
            Some(RowEdit {
                list: vec![],
                from: 0,
                to: Some(1),
            })
        };
        assert_eq!(
            edit("[\n  1, /* one */\n  2, /* two */\n]", "[2,1]", swap()),
            "[\n  2, /* two */\n  1, /* one */\n]"
        );
        assert_eq!(
            edit("[1, /* two */ 2]", "[2,1]", swap()),
            "[/* two */ 2, 1]"
        );
    }

    #[test]
    fn inline_notes_allow_json5_space_and_stay_trailing_across_moves() {
        let source = "{a:1 /* note */\u{00a0}}";
        assert_eq!(edit(source, "{a:2}", None), source.replace('1', "2"));
        let swap = || {
            Some(RowEdit {
                list: vec![],
                from: 0,
                to: Some(1),
            })
        };
        let moved = edit("[1, 2, /* two */\n3]", "[2,1,3]", swap());
        let again = edit(&moved, "[1,2,3]", swap());
        assert!(again.contains("2, /* two */"), "{again}");
    }

    #[test]
    fn deleting_a_row_keeps_other_gaps() {
        let middle = RowEdit {
            list: vec![],
            from: 1,
            to: None,
        };
        assert_eq!(
            edit("[1,\n 2, // note\n 3]", "[1,3]", Some(middle)),
            "[1, // note\n 3]"
        );
        let remove = RowEdit {
            list: vec![],
            from: 0,
            to: None,
        };
        assert_eq!(
            edit("[1, 2,   3, 4]", "[2,3,4]", Some(remove)),
            "[2,   3, 4]"
        );
    }

    #[test]
    fn notes_at_the_edges_of_a_collection_stay_in_place() {
        assert_eq!(edit("{a:1, /* end */}", "{a:2}", None), "{a:2, /* end */}");
        let swap = || {
            Some(RowEdit {
                list: vec![],
                from: 0,
                to: Some(1),
            })
        };
        let moved = edit("[// one\n 1, 2]", "[2,1]", swap());
        let again = edit(&moved, "[1,2]", swap());
        assert!(again.contains("// one\n 1"), "{again}");
    }

    #[test]
    fn move_even_equal_rows_with_their_comments() {
        let source =
            "{ a: [\n  // first\n  { n: 1 }, // one\n  /* second */ { n: 0x1 } // two\n] }";
        let moved = edit(
            source,
            source,
            Some(RowEdit {
                list: vec![Step::Key("a".into())],
                from: 0,
                to: Some(1),
            }),
        );
        assert_eq!(
            moved,
            "{ a: [\n  /* second */ { n: 0x1 }, // two\n  // first\n  { n: 1 } // one\n] }"
        );
        let removed = edit(
            &moved,
            "{a:[{n:1}]}",
            Some(RowEdit {
                list: vec![Step::Key("a".into())],
                from: 1,
                to: None,
            }),
        );
        assert!(removed.contains("0x1"));
        for comment in ["// first", "// one", "/* second */", "// two"] {
            assert_eq!(removed.matches(comment).count(), 1, "{removed}");
        }
    }

    #[test]
    fn removing_or_replacing_a_subtree_keeps_its_comments() {
        let source =
            "{ /* lead */ a /* key */: [1, // inside\n '/* string */'], // tail\n b: 'ok' }";
        for new in ["{b:'ok'}", "{a:2,b:'ok'}"] {
            let text = edit(source, new, None);
            for comment in ["/* lead */", "/* key */", "// inside", "// tail"] {
                assert_eq!(text.matches(comment).count(), 1, "{text}");
            }
            assert!(!text.contains("string"));
            assert!(text.contains("b: 'ok'"));
        }
    }

    #[test]
    fn moving_a_line_comment_never_hides_the_next_value() {
        let moved = edit(
            "[1, 2, // second\n 3]",
            "[2,1,3]",
            Some(RowEdit {
                list: vec![],
                from: 0,
                to: Some(1),
            }),
        );
        assert!(moved.starts_with("[2, // second\n"), "{moved}");
    }

    #[test]
    fn add_to_an_empty_collection_or_after_a_line_comment() {
        assert_eq!(
            edit("{a:[], b:{}}", "{a:[1],b:{x:1}}", None),
            "{a:[1], b:{ x: 1 }}"
        );
        assert_eq!(
            edit("{\n    a: 1 // a\n}", "{a:1,b:2}", None),
            "{\n    a: 1, // a\n    b: 2\n}"
        );
    }
}
