//! The script editor: a mod's Luau script as text, with its syntax
//! colored, line numbers, and the lines the script runtime failed to load
//! marked.

use bevy_egui::egui::{
    self, Color32, FontId, ScrollArea, TextEdit, TextFormat, Ui, text::LayoutJob,
};

use crate::{editor::ScriptDoc, form::ERROR};

/// Luau's keywords.
const KEYWORDS: [&str; 26] = [
    "and", "break", "continue", "do", "else", "elseif", "end", "export", "false", "for",
    "function", "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true",
    "type", "typeof", "until", "while", "self",
];

/// What a run of a script's text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    Comment,
    String,
    Number,
    /// A name called as a function.
    Call,
}

impl Token {
    fn color(self) -> Color32 {
        match self {
            Token::Plain => Color32::from_gray(215),
            Token::Keyword => Color32::from_rgb(200, 140, 230),
            Token::Comment => Color32::from_rgb(110, 140, 110),
            Token::String => Color32::from_rgb(220, 180, 110),
            Token::Number => Color32::from_rgb(140, 200, 230),
            Token::Call => Color32::from_rgb(120, 180, 250),
        }
    }
}

/// Splits Luau source into colored runs: each a token and its byte range.
pub fn tokens(text: &str) -> Vec<(Token, std::ops::Range<usize>)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut plain_start = 0;
    let push = |out: &mut Vec<_>, token, range: std::ops::Range<usize>, plain_start: &mut usize| {
        if *plain_start < range.start {
            out.push((Token::Plain, *plain_start..range.start));
        }
        *plain_start = range.end;
        out.push((token, range));
    };
    // The end of a `[[ ... ]]` or `[==[ ... ]==]` that opens at `at`, if one does.
    let long_bracket = |at: usize| -> Option<usize> {
        let rest = &text[at..];
        let level = rest
            .strip_prefix('[')?
            .bytes()
            .take_while(|b| *b == b'=')
            .count();
        if rest.as_bytes().get(1 + level) != Some(&b'[') {
            return None;
        }
        let close = format!("]{}]", "=".repeat(level));
        let body = at + level + 2;
        Some(
            text[body..]
                .find(&close)
                .map_or(text.len(), |end| body + end + close.len()),
        )
    };
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'-' && bytes.get(i + 1) == Some(&b'-') {
            let end = long_bracket(i + 2)
                .unwrap_or_else(|| text[i..].find('\n').map_or(text.len(), |end| i + end));
            push(&mut out, Token::Comment, i..end, &mut plain_start);
            i = end;
        } else if c == b'"' || c == b'\'' || c == b'`' {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end] != c && bytes[end] != b'\n' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            let end = (end + 1).min(bytes.len());
            push(&mut out, Token::String, i..end, &mut plain_start);
            i = end;
        } else if c == b'['
            && let Some(end) = long_bracket(i)
        {
            push(&mut out, Token::String, i..end, &mut plain_start);
            i = end;
        } else if c.is_ascii_digit() && (i == 0 || !is_word(bytes[i - 1])) {
            let end = i + text[i..]
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_'))
                .unwrap_or(text.len() - i);
            push(&mut out, Token::Number, i..end, &mut plain_start);
            i = end;
        } else if is_word(c) && (i == 0 || !is_word(bytes[i - 1])) {
            // By char, not byte: a char beyond ASCII is part of a word
            // whatever its low byte.
            let end = i + text[i..]
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || !ch.is_ascii()))
                .unwrap_or(text.len() - i);
            let word = &text[i..end];
            let next = text[end..].trim_start_matches([' ', '\t']).chars().next();
            if KEYWORDS.contains(&word) {
                push(&mut out, Token::Keyword, i..end, &mut plain_start);
            } else if matches!(next, Some('(') | Some('"') | Some('{')) {
                push(&mut out, Token::Call, i..end, &mut plain_start);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    if plain_start < text.len() {
        out.push((Token::Plain, plain_start..text.len()));
    }
    out
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// `text` laid out with its syntax colored, a line of text to a row (no
/// wrapping), so the line numbers beside it line up.
fn highlight(text: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = FontId::monospace(13.0);
    for (token, range) in tokens(text) {
        job.append(
            &text[range],
            0.0,
            TextFormat::simple(font.clone(), token.color()),
        );
    }
    job.wrap.max_width = f32::INFINITY;
    job
}

/// The lines `errors` (the loader's, for this script) point at.
pub fn error_lines(errors: &[String], asset_path: &str) -> Vec<(u32, String)> {
    errors
        .iter()
        .filter_map(|error| {
            let rest = error.strip_prefix(asset_path)?.strip_prefix(':')?;
            let (line, message) = rest.split_once(':')?;
            Some((line.trim().parse().ok()?, message.trim().to_string()))
        })
        .collect()
}

/// Shows the script for editing. Returns whether its text changed.
pub fn show(ui: &mut Ui, script: &mut ScriptDoc, errors: &[(u32, String)], now: f64) -> bool {
    let before = script.text.clone();
    let lines = script.text.lines().count().max(1) + script.text.ends_with('\n') as usize;
    let mut changed = false;
    ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            // Line numbers, the lines with errors in red.
            let font = FontId::monospace(13.0);
            let mut numbers = LayoutJob::default();
            for line in 1..=lines {
                let failing = errors.iter().any(|(at, _)| *at as usize == line);
                let color = if failing {
                    ERROR
                } else {
                    Color32::from_gray(110)
                };
                let text = format!("{line:>4}{}\n", if failing { "•" } else { " " });
                numbers.append(&text, 0.0, TextFormat::simple(font.clone(), color));
            }
            ui.label(numbers);
            let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _wrap_width: f32| {
                ui.fonts_mut(|fonts| fonts.layout_job(highlight(text.as_str())))
            };
            let response = ui.add(
                TextEdit::multiline(&mut script.text)
                    .id(egui::Id::new(("script", &script.file)))
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(lines.max(30))
                    .lock_focus(true)
                    .layouter(&mut layouter),
            );
            changed = response.changed();
        });
    });
    if changed {
        script.changed_from(before, now);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(Token, &str)> {
        tokens(text)
            .into_iter()
            .filter(|(token, _)| *token != Token::Plain)
            .map(|(token, range)| (token, &text[range]))
            .collect()
    }

    #[test]
    fn luau_is_split_into_tokens() {
        assert_eq!(
            kinds("local x = 3 -- three\nprint(\"hi\") --[[ a\nb ]] return x2"),
            vec![
                (Token::Keyword, "local"),
                (Token::Number, "3"),
                (Token::Comment, "-- three"),
                (Token::Call, "print"),
                (Token::String, "\"hi\""),
                (Token::Comment, "--[[ a\nb ]]"),
                (Token::Keyword, "return"),
            ]
        );
        assert_eq!(
            kinds("s = [==[ long ]==]"),
            vec![(Token::String, "[==[ long ]==]")]
        );
        assert_eq!(kinds("'it\\'s'"), vec![(Token::String, "'it\\'s'")]);
    }

    /// Every run is in order and they cover the text, whatever it holds.
    #[test]
    fn tokens_cover_every_script() {
        let scripts = defaria_core::content::assets_dir().join("test-mods/fixture/scripts");
        let mut texts: Vec<String> = std::fs::read_dir(scripts)
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        texts.extend([
            "--[[ unclosed".into(),
            "\"unclosed".into(),
            "é = 1".into(),
            // Chars whose low byte is ASCII punctuation once hung it.
            "x = 1 — 2".into(),
            " 中".into(),
            String::new(),
        ]);
        for text in texts {
            let mut at = 0;
            for (_, range) in tokens(&text) {
                assert_eq!(range.start, at, "{text}");
                at = range.end;
            }
            assert_eq!(at, text.len());
        }
    }

    #[test]
    fn errors_name_their_lines() {
        let errors = vec![
            "mods/m/scripts/a.luau:3: Expected identifier (mod `m`, loading `m:a`)".to_string(),
            "mods/m/scripts/b.luau:1: other".to_string(),
        ];
        assert_eq!(
            error_lines(&errors, "mods/m/scripts/a.luau"),
            vec![(
                3,
                "Expected identifier (mod `m`, loading `m:a`)".to_string()
            )]
        );
    }
}
