// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llkeywords.cpp, llui/llkeywords.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LSL token colors, following LLKeywords::findSegments / processTokensGroup
//! (Firestorm indra/llui/llkeywords.cpp, originally LGPL 2.1). Built-in names
//! come from the LSL keywords in use (`crate::lsl_keywords`: the Legacy Viewer's
//! keywords_lsl_default.xml, or the region's). Custom functions are also
//! recognized at declarations and calls. SLua scripts use the Lua rules of
//! LLKeywords::processTokens / findSegments (`mLuauLanguage`) and the bundled
//! SLua keywords (`lsl_keywords::lua`). This lexer never changes the source.

use super::settings::{ColorRole, ScriptSettings};
use crate::lsl_keywords::{self, Group};
use crate::theme::Palette;
use egui::{
    Color32, FontId, TextFormat,
    text::{LayoutJob, LayoutSection},
};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Kind {
    Plain,
    Variable,
    Keyword,
    Type,
    Event,
    Function,
    Constant,
    Number,
    String,
    Comment,
    Float,
    Section,
    StringConstant,
    Compound,
    Preprocessor,
}

impl Kind {
    fn role(self) -> ColorRole {
        match self {
            Self::Plain => ColorRole::Text,
            Self::Variable => ColorRole::Variable,
            Self::Keyword => ColorRole::Control,
            Self::Type => ColorRole::Type,
            Self::Event => ColorRole::Event,
            Self::Function => ColorRole::Function,
            Self::Constant => ColorRole::Constant,
            Self::Number => ColorRole::Integer,
            Self::String => ColorRole::String,
            Self::Comment => ColorRole::Comment,
            Self::Float => ColorRole::Float,
            Self::Section => ColorRole::Section,
            Self::StringConstant => ColorRole::StringConstant,
            Self::Compound => ColorRole::Compound,
            Self::Preprocessor => ColorRole::Preprocessor,
        }
    }
}

/// The keywords a script is colored with: SLua's, or the LSL ones in use.
pub(super) fn catalog(lua: bool) -> &'static lsl_keywords::Catalog {
    if lua { lsl_keywords::lua() } else { lsl_keywords::current() }
}

/// A built-in name's kind.
fn keyword(name: &str, lua: bool) -> Option<Kind> {
    catalog(lua).word(name).map(|group| match group {
        Group::Control => Kind::Keyword,
        Group::Type => Kind::Type,
        Group::Event => Kind::Event,
        Group::Function => Kind::Function,
        Group::Constant => Kind::Constant,
    })
}

#[derive(Clone)]
pub(super) struct Token {
    pub(super) bytes: Range<usize>,
    pub(super) kind: Kind,
}

/// How a token may be read by a caller that scans code structure: a word, a
/// literal atom, one punctuation character, or a token whose inside is not
/// code (space, comment, preprocessor line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lex {
    Word,
    Atom,
    Punct,
    Space,
    Comment,
    Directive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Lexed {
    pub bytes: Range<usize>,
    pub kind: Lex,
}

pub(super) fn matching_open_brace(source: &str, close: usize) -> Option<usize> {
    let mut stack = Vec::new();
    for token in tokens(source, false) {
        if token.bytes.start > close {
            break;
        }
        if token.kind != Kind::Plain {
            continue;
        }
        match &source[token.bytes.clone()] {
            "{" => stack.push(token.bytes.start),
            "}" if token.bytes.start == close => return stack.pop(),
            "}" => {
                stack.pop();
            }
            _ => {}
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ColorLiteral {
    pub bytes: Range<usize>,
    pub components: [Range<usize>; 3],
    pub rgb: crate::ui::color_picker::Rgb,
}

fn color_literals(source: &str, tokens: &[Token]) -> Vec<ColorLiteral> {
    let code: Vec<_> = tokens
        .iter()
        .filter(|t| t.kind != Kind::Comment && !source[t.bytes.clone()].trim().is_empty())
        .collect();
    let mut colors = Vec::new();
    for (i, token) in code.iter().enumerate() {
        if token.kind != Kind::Plain || &source[token.bytes.clone()] != "<" {
            continue;
        }
        let mut at = i + 1;
        let mut rgb = [0.0; 3];
        let mut components = [0..0, 0..0, 0..0];
        let valid = (0..3).all(|n| {
            let Some(first) = code.get(at) else { return false };
            let start = first.bytes.start;
            let sign = match &source[first.bytes.clone()] {
                "-" => {
                    at += 1;
                    -1.0
                }
                "+" => {
                    at += 1;
                    1.0
                }
                _ => 1.0,
            };
            let Some(number) = code.get(at).filter(|t| matches!(t.kind, Kind::Number | Kind::Float)) else {
                return false;
            };
            let text = &source[number.bytes.clone()];
            let value = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                u32::from_str_radix(hex, 16).ok().map(f64::from)
            } else {
                text.parse::<f64>().ok()
            };
            let Some(value) = value.map(|v| v * sign).filter(|v| (0.0..=1.0).contains(v)) else {
                return false;
            };
            rgb[n] = value as f32;
            components[n] = start..number.bytes.end;
            at += 1;
            let separator = if n == 2 { ">" } else { "," };
            if !code
                .get(at)
                .is_some_and(|t| t.kind == Kind::Plain && &source[t.bytes.clone()] == separator)
            {
                return false;
            }
            at += 1;
            true
        });
        if valid {
            colors.push(ColorLiteral {
                bytes: token.bytes.start..code[at - 1].bytes.end,
                components,
                rgb,
            });
        }
    }
    colors
}

pub(super) fn colors(source: &str) -> Vec<ColorLiteral> {
    color_literals(source, &tokens(source, false))
}

pub(super) fn block_comment_at(source: &str, at: usize) -> Option<Range<usize>> {
    tokens(source, false)
        .into_iter()
        .find(|token| {
            token.kind == Kind::Comment
                && token.bytes.contains(&at)
                && source[token.bytes.clone()].starts_with("/*")
                && source[token.bytes.clone()].ends_with("*/")
        })
        .map(|token| token.bytes)
}

pub(super) fn brace_pairs(source: &str) -> Vec<(usize, usize)> {
    brace_pairs_tokens(&tokens(source, false), source)
}

/// [`brace_pairs`] over tokens already lexed (the editor's shared
/// tokenization), so the fold scan does not lex the text again.
pub(super) fn brace_pairs_tokens(tokens: &[Token], source: &str) -> Vec<(usize, usize)> {
    let mut stack = Vec::new();
    let mut pairs = Vec::new();
    for token in tokens.iter().cloned() {
        if token.kind != Kind::Plain {
            continue;
        }
        match &source[token.bytes.clone()] {
            "{" => stack.push(token.bytes.start),
            "}" => {
                if let Some(open) = stack.pop() {
                    pairs.push((open, token.bytes.start));
                }
            }
            _ => {}
        }
    }
    pairs.sort_unstable();
    pairs
}

pub(super) const COLOR_SPACE: f32 = 20.0;

fn color_spacing(job: &mut LayoutJob, colors: &[ColorLiteral]) {
    let mut starts = colors.iter().map(|c| c.bytes.start).peekable();
    let mut sections = Vec::new();
    for section in job.sections.drain(..) {
        let mut start = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        let mut spacing = 0.0;
        while start < end {
            if starts.peek() == Some(&start) {
                spacing = COLOR_SPACE;
                starts.next();
            }
            let limit = starts.peek().copied().unwrap_or(end).min(end);
            sections.push(LayoutSection {
                leading_space: spacing,
                byte_range: start.into()..limit.into(),
                format: section.format.clone(),
            });
            start = limit;
            spacing = 0.0;
        }
    }
    job.sections = sections;
}

fn identifier_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn number_end(bytes: &[u8], mut end: usize) -> usize {
    if bytes[end] == b'0' && matches!(bytes.get(end + 1), Some(b'x' | b'X')) {
        end += 2;
        while bytes.get(end).is_some_and(u8::is_ascii_hexdigit) {
            end += 1;
        }
        return end;
    }
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
            exponent += 1;
        }
        let digits = exponent;
        while bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
            exponent += 1;
        }
        if exponent != digits {
            end = exponent;
        }
    }
    end
}

fn tokens(source: &str, lua: bool) -> Vec<Token> {
    let mut result = if lua { lua_lex(source) } else { lsl_lex(source) };
    resolve(source, &mut result, lua);
    result
}

/// The shared tokenization of a source version: lexing and resolving
/// a whole text per subsystem cost several passes per keystroke, so
/// the editor tokenizes once (cached in `Tools`) and every consumer
/// reads the same tokens.
pub(super) fn tokenize(source: &str, lua: bool) -> Vec<Token> {
    tokens(source, lua)
}

/// The tokens of `source` as [`Lexed`], in order, covering every byte.
pub(super) fn lexed(source: &str, lua: bool) -> Vec<Lexed> {
    lexed_tokens(&tokens(source, lua), source)
}

/// [`lexed`] over tokens already lexed (the shared tokenization).
pub(super) fn lexed_tokens(tokens: &[Token], source: &str) -> Vec<Lexed> {
    tokens
        .iter()
        .cloned()
        .map(|token| {
            let kind = match token.kind {
                Kind::String | Kind::Number | Kind::Float => Lex::Atom,
                Kind::Comment => Lex::Comment,
                Kind::Preprocessor => Lex::Directive,
                Kind::Plain => {
                    if source[token.bytes.clone()].chars().all(char::is_whitespace) {
                        Lex::Space
                    } else {
                        Lex::Punct
                    }
                }
                _ => Lex::Word,
            };
            Lexed { bytes: token.bytes, kind }
        })
        .collect()
}

fn lsl_lex(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut result = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let start = cursor;
        // Every cursor movement below ends on a UTF-8 boundary.
        let c = source[cursor..].chars().next().expect("cursor inside source");
        let kind = if bytes[cursor..].starts_with(b"//") {
            cursor = source[cursor..].find('\n').map_or(bytes.len(), |n| cursor + n);
            Kind::Comment
        } else if bytes[cursor..].starts_with(b"/*") {
            cursor = source[cursor + 2..].find("*/").map_or(bytes.len(), |n| cursor + 2 + n + 2);
            Kind::Comment
        } else if c == '#' && source[..cursor].rsplit('\n').next().is_some_and(|line| line.trim().is_empty()) {
            cursor = source[cursor..].find('\n').map_or(bytes.len(), |n| cursor + n);
            Kind::Preprocessor
        } else if c == '"' {
            cursor += 1;
            while cursor < bytes.len() {
                let c = source[cursor..].chars().next().expect("cursor inside string");
                cursor += c.len_utf8();
                if c == '"' {
                    break;
                }
                if c == '\\'
                    && let Some(escaped) = source[cursor..].chars().next()
                {
                    cursor += escaped.len_utf8();
                }
            }
            Kind::String
        } else if c.is_ascii_digit() || (c == '.' && bytes.get(cursor + 1).is_some_and(u8::is_ascii_digit)) {
            cursor = number_end(bytes, cursor);
            if source[start..cursor].contains(['.', 'e', 'E'])
                && !source[start..cursor].starts_with("0x")
                && !source[start..cursor].starts_with("0X")
            {
                Kind::Float
            } else {
                Kind::Number
            }
        } else if identifier_start(c) {
            cursor += c.len_utf8();
            while let Some(c) = source[cursor..].chars().next() {
                if c != '_' && !c.is_alphanumeric() {
                    break;
                }
                cursor += c.len_utf8();
            }
            Kind::Variable
        } else {
            cursor += c.len_utf8();
            if c.is_whitespace() {
                while let Some(c) = source[cursor..].chars().next() {
                    if !c.is_whitespace() {
                        break;
                    }
                    cursor += c.len_utf8();
                }
            }
            Kind::Plain
        };
        result.push(Token {
            bytes: start..cursor,
            kind,
        });
    }
    result
}

/// The end of a Lua long bracket opened at `at` (`[[`, `[==[`), or of the
/// source when it is not closed; None when `at` opens none.
fn long_bracket(source: &str, at: usize) -> Option<usize> {
    let rest = source.get(at..)?.strip_prefix('[')?;
    let level = rest.len() - rest.trim_start_matches('=').len();
    rest[level..].strip_prefix('[')?;
    let close = format!("]{}]", "=".repeat(level));
    let body = at + 1 + level + 1;
    Some(source[body..].find(&close).map_or(source.len(), |n| body + n + close.len()))
}

/// Luau numbers: `0x`, `0b`, `_` separators, fractions and exponents.
fn lua_number_end(bytes: &[u8], start: usize) -> usize {
    let digits = |mut end: usize, hex: bool| {
        while bytes
            .get(end)
            .is_some_and(|b| *b == b'_' || if hex { b.is_ascii_hexdigit() } else { b.is_ascii_digit() })
        {
            end += 1;
        }
        end
    };
    if bytes[start] == b'0' && matches!(bytes.get(start + 1), Some(b'x' | b'X' | b'b' | b'B')) {
        return digits(start + 2, true);
    }
    let mut end = digits(start, false);
    if bytes.get(end) == Some(&b'.') {
        end = digits(end + 1, false);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let after = digits(sign, false);
        if after != sign {
            end = after;
        }
    }
    end
}

fn identifier_end(source: &str, mut cursor: usize) -> usize {
    while let Some(c) = source[cursor..].chars().next() {
        if c != '_' && !c.is_alphanumeric() {
            break;
        }
        cursor += c.len_utf8();
    }
    cursor
}

/// SLua tokens: `--` and `--[[ ]]` comments, '…', "…", `…` and `[[ ]]`
/// strings. A dotted name is one token when the catalog knows it whole
/// (`ll.Say`, `string.format`); otherwise its parts are read one by one,
/// as LLKeywords::findSegments falls back to them.
fn lua_lex(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let words = lsl_keywords::lua();
    let mut result = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let start = cursor;
        // Every cursor movement below ends on a UTF-8 boundary.
        let c = source[cursor..].chars().next().expect("cursor inside source");
        let kind = if bytes[cursor..].starts_with(b"--") {
            cursor = long_bracket(source, cursor + 2).unwrap_or_else(|| source[cursor..].find('\n').map_or(bytes.len(), |n| cursor + n));
            Kind::Comment
        } else if let Some(end) = long_bracket(source, cursor) {
            cursor = end;
            Kind::String
        } else if matches!(c, '"' | '\'' | '`') {
            cursor += 1;
            while let Some(d) = source[cursor..].chars().next() {
                // an unclosed quote stops at the end of its line
                if d == '\n' {
                    break;
                }
                cursor += d.len_utf8();
                if d == c {
                    break;
                }
                if d == '\\'
                    && let Some(escaped) = source[cursor..].chars().next()
                {
                    cursor += escaped.len_utf8();
                }
            }
            Kind::String
        } else if c.is_ascii_digit() || (c == '.' && bytes.get(cursor + 1).is_some_and(u8::is_ascii_digit)) {
            cursor = lua_number_end(bytes, cursor);
            let text = &source[start..cursor];
            if !text.starts_with("0x") && !text.starts_with("0X") && text.contains(['.', 'e', 'E']) {
                Kind::Float
            } else {
                Kind::Number
            }
        } else if identifier_start(c) {
            cursor = identifier_end(source, cursor);
            let mut chain = cursor;
            while bytes.get(chain) == Some(&b'.') && source[chain + 1..].chars().next().is_some_and(identifier_start) {
                chain = identifier_end(source, chain + 1);
                if words.word(&source[start..chain]).is_some() {
                    cursor = chain;
                }
            }
            Kind::Variable
        } else {
            cursor += c.len_utf8();
            if c.is_whitespace() {
                while let Some(c) = source[cursor..].chars().next() {
                    if !c.is_whitespace() {
                        break;
                    }
                    cursor += c.len_utf8();
                }
            }
            Kind::Plain
        };
        result.push(Token {
            bytes: start..cursor,
            kind,
        });
    }
    result
}

/// Names become keywords, functions or variables. LSL's `default`, state
/// names and jump labels are sections.
fn resolve(source: &str, result: &mut [Token], lua: bool) {
    // Skip comments and whitespace when recognizing custom function calls.
    // A reverse pass avoids repeatedly scanning long comment blocks.
    let mut next_code = "";
    for token in result.iter_mut().rev() {
        let text = &source[token.bytes.clone()];
        if token.kind == Kind::Variable {
            token.kind = keyword(text, lua).unwrap_or(if next_code == "(" { Kind::Function } else { Kind::Variable });
            if text == "default" && !lua {
                token.kind = Kind::Section;
            }
            if token.kind == Kind::Constant
                && let Some(entry) = catalog(lua).entry(text)
            {
                token.kind = match entry.data_type.as_str() {
                    "string" | "key" => Kind::StringConstant,
                    "vector" | "rotation" | "quaternion" | "list" => Kind::Compound,
                    _ => Kind::Constant,
                };
            }
        }
        if token.kind != Kind::Comment && !text.chars().all(char::is_whitespace) {
            next_code = text;
        }
    }
    if lua {
        return;
    }
    // Labels and state names are not variables (jump label; @label; state name).
    let mut previous_code = "";
    for token in result.iter_mut() {
        let text = &source[token.bytes.clone()];
        if token.kind == Kind::Variable && matches!(previous_code, "state" | "jump" | "@") {
            token.kind = Kind::Section;
        }
        if token.kind != Kind::Comment && !text.chars().all(char::is_whitespace) {
            previous_code = text;
        }
    }
}

/// Semantic colors shared with fenced LSL in notecards. Tokenize on the
/// document worker; resolve the current skin and custom colors when drawing.
pub(crate) fn highlight(source: &str) -> Vec<(Range<usize>, ColorRole)> {
    tokens(source, false)
        .into_iter()
        .map(|token| (token.bytes, token.kind.role()))
        .collect()
}

#[cfg(test)]
pub(super) fn overview_lines(source: &str, lua: bool, tab: usize) -> Vec<(Option<(usize, usize)>, ColorRole)> {
    overview_lines_tokens(&tokens(source, lua), source, tab)
}

/// [`overview_lines`] over tokens already lexed (the shared
/// tokenization), so the minimap does not lex the text again.
pub(super) fn overview_lines_tokens(tokens: &[Token], source: &str, tab: usize) -> Vec<(Option<(usize, usize)>, ColorRole)> {
    let spans = tokens;
    let mut token = 0;
    let mut start = 0;
    source
        .split('\n')
        .map(|line| {
            let trimmed = line.trim_end();
            let content = trimmed.trim_start();
            let byte = start + trimmed.len() - content.len();
            while token < spans.len() && spans[token].bytes.end <= byte {
                token += 1;
            }
            let role = spans
                .get(token)
                .filter(|span| span.bytes.contains(&byte))
                .map_or(ColorRole::Text, |span| span.kind.role());
            let columns = |text: &str| {
                let tab = tab.max(1);
                let mut column = 0usize;
                for ch in text.chars() {
                    column += if ch == '\t' { super::indent::next_stop(column, tab) } else { 1 };
                }
                column
            };
            let bar = if content.is_empty() {
                None
            } else {
                let left = columns(&trimmed[..trimmed.len() - content.len()]);
                Some((left, columns(trimmed)))
            };
            start += line.len() + 1;
            (bar, role)
        })
        .collect()
}

#[derive(PartialEq)]
struct Style {
    font: FontId,
    colors: [Color32; 15],
    query: String,
    insensitive: bool,
    whole_words: bool,
    highlight: Color32,
}

impl Style {
    fn new(p: &Palette, font: FontId, settings: &ScriptSettings, query: &str, insensitive: bool, whole_words: bool) -> Self {
        Self {
            font,
            colors: [
                Kind::Plain,
                Kind::Variable,
                Kind::Keyword,
                Kind::Type,
                Kind::Event,
                Kind::Function,
                Kind::Constant,
                Kind::Number,
                Kind::String,
                Kind::Comment,
                Kind::Float,
                Kind::Section,
                Kind::StringConstant,
                Kind::Compound,
                Kind::Preprocessor,
            ]
            .map(|kind| settings.color(kind.role(), p)),
            query: query.into(),
            insensitive,
            whole_words,
            highlight: p.amber.gamma_multiply(0.3),
        }
    }
}

/// Tokenization and formats are cached per document, including skin/font changes.
/// egui separately caches the shaped galley for the resulting layout job.
/// The shared byte prefix of `a` and `b`, by chunked compares.
pub(super) fn common_prefix_bytes(a: &[u8], b: &[u8]) -> usize {
    let mut n = 0;
    while n + 32 <= a.len().min(b.len()) && a[n..n + 32] == b[n..n + 32] {
        n += 32;
    }
    n += a[n..].iter().zip(&b[n..]).take_while(|(x, y)| x == y).count();
    n
}

/// The shared byte suffix of `a` and `b`, at most `within` bytes.
pub(super) fn common_suffix_bytes(a: &[u8], b: &[u8], within: usize) -> usize {
    let mut n = 0;
    while n + 32 <= within && a[a.len() - n - 32..a.len() - n] == b[b.len() - n - 32..b.len() - n] {
        n += 32;
    }
    while n < within && a[a.len() - 1 - n] == b[b.len() - 1 - n] {
        n += 1;
    }
    n
}

#[derive(Default)]
pub(super) struct Highlighter {
    style: Option<Style>,
    /// The keywords' generation the job was colored with
    /// (`lsl_keywords::generation`): a region's own keywords recolor it.
    keywords: u64,
    lua: bool,
    job: LayoutJob,
    pub colors: Vec<ColorLiteral>,
    /// The tokens the cached job was built from, for splicing a new
    /// job out of it at the next edit instead of re-sectioning all.
    prev_tokens: Option<std::sync::Arc<Vec<Token>>>,
    /// Character-indexed Find matches, cached with the highlighted layout.
    matches: Vec<Range<usize>>,
}

/// The merged-format sections for a token run.
fn sections_for_tokens(tokens: &[Token], style: &Style) -> Vec<LayoutSection> {
    let mut sections: Vec<LayoutSection> = Vec::new();
    for token in tokens.iter().cloned() {
        let format = TextFormat {
            font_id: style.font.clone(),
            color: style.colors[token.kind as usize],
            ..Default::default()
        };
        if let Some(last) = sections.last_mut()
            && last.format == format
        {
            last.byte_range.end = token.bytes.end.into();
        } else {
            sections.push(LayoutSection {
                leading_space: 0.0,
                byte_range: token.bytes.start.into()..token.bytes.end.into(),
                format,
            });
        }
    }
    sections
}

/// SLua semantic colors for read-only previews.
pub(super) fn highlight_lua(source: &str) -> Vec<(Range<usize>, ColorRole)> {
    tokens(source, true)
        .into_iter()
        .map(|token| (token.bytes, token.kind.role()))
        .collect()
}

impl Highlighter {
    #[cfg(test)]
    pub(super) fn layout(&mut self, source: &str, p: &Palette, font: FontId) -> LayoutJob {
        self.custom(source, p, font, &ScriptSettings::default(), "", false, false, false)
    }

    /// Reuse highlighted matches only for the source and search options
    /// that produced them. An edit can invalidate the cache mid-frame.
    pub(super) fn matches_for(&self, source: &str, query: &str, insensitive: bool, whole_words: bool) -> Option<&[Range<usize>]> {
        (self.job.text == source
            && self
                .style
                .as_ref()
                .is_some_and(|style| style.query == query && style.insensitive == insensitive && style.whole_words == whole_words))
        .then_some(self.matches.as_slice())
    }

    /// Rebuild the job by splicing the previous one at the edit:
    /// sections before and after the changed tokens are reused (the
    /// latter shifted), only the middle is re-sectioned. For the
    /// same style, keywords and language as the cached job, with no
    /// search query and no colour literals (their spacing pass is
    /// whole-job). `None` falls back to the full build.
    fn incremental_job(&self, source: &str, tokens: &[Token], style: &Style) -> Option<LayoutJob> {
        if self.style.as_ref() != Some(style) || !self.colors.is_empty() {
            return None;
        }
        let old_tokens = self.prev_tokens.as_ref()?;
        let old: &[Token] = old_tokens;
        let old_text = &self.job.text;
        let same_token = |a: &Token, b: &Token| {
            a.kind == b.kind && a.bytes.len() == b.bytes.len() && old_text[a.bytes.clone()] == source[b.bytes.clone()]
        };
        let mut lo = 0;
        while lo < old.len() && lo < tokens.len() && old[lo].bytes == tokens[lo].bytes && same_token(&old[lo], &tokens[lo]) {
            lo += 1;
        }
        let delta = source.len() as isize - old_text.len() as isize;
        let (mut hi_old, mut hi_new) = (old.len(), tokens.len());
        while hi_old > lo && hi_new > lo {
            let (o, n) = (&old[hi_old - 1], &tokens[hi_new - 1]);
            if o.kind != n.kind
                || o.bytes.len() != n.bytes.len()
                || n.bytes.start as isize - o.bytes.start as isize != delta
                || old_text[o.bytes.clone()] != source[n.bytes.clone()]
            {
                break;
            }
            hi_old -= 1;
            hi_new -= 1;
        }
        if !self.lua {
            // A colour literal (<r, g, b>) reaching into or out of the
            // spliced middle needs the full spacing pass.
            let lt = |t: &Token| t.kind != Kind::Comment && &source[t.bytes.clone()] == "<";
            if tokens[lo..hi_new].iter().any(lt) || tokens[lo.saturating_sub(8)..lo].iter().any(lt) {
                return None;
            }
        }
        let middle_start = if lo < tokens.len() { tokens[lo].bytes.start } else { source.len() };
        let middle_end_old = if hi_old < old.len() {
            old[hi_old].bytes.start
        } else {
            old_text.len()
        };
        let middle_end_new = if hi_new < tokens.len() {
            tokens[hi_new].bytes.start
        } else {
            source.len()
        };
        let mut sections: Vec<LayoutSection> = Vec::with_capacity(self.job.sections.len() + (hi_new - lo));
        for section in &self.job.sections {
            let end = section.byte_range.end.0;
            if end <= middle_start {
                sections.push(section.clone());
            } else {
                if section.byte_range.start.0 < middle_start {
                    let mut cut = section.clone();
                    cut.byte_range.end = middle_start.into();
                    sections.push(cut);
                }
                break;
            }
        }
        sections.extend(sections_for_tokens(&tokens[lo..hi_new], style));
        for section in &self.job.sections {
            if section.byte_range.end.0 <= middle_end_old {
                continue;
            }
            let mut shifted = section.clone();
            let new_start = if section.byte_range.start.0 < middle_end_old {
                middle_end_new
            } else {
                (section.byte_range.start.0 as isize + delta) as usize
            };
            let new_end = (section.byte_range.end.0 as isize + delta) as usize;
            shifted.byte_range = new_start.into()..new_end.into();
            sections.push(shifted);
        }
        Some(LayoutJob {
            text: source.into(),
            sections,
            ..Default::default()
        })
    }

    pub(super) fn custom(
        &mut self,
        source: &str,
        p: &Palette,
        font: FontId,
        settings: &ScriptSettings,
        query: &str,
        insensitive: bool,
        whole_words: bool,
        lua: bool,
    ) -> LayoutJob {
        self.custom_tokens(
            source,
            p,
            font,
            settings,
            query,
            insensitive,
            whole_words,
            lua,
            &std::sync::Arc::new(tokens(source, lua)),
        )
    }

    /// [`Self::custom`] over tokens already lexed (the shared
    /// tokenization), for the editor's layouter.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn custom_tokens(
        &mut self,
        source: &str,
        p: &Palette,
        font: FontId,
        settings: &ScriptSettings,
        query: &str,
        insensitive: bool,
        whole_words: bool,
        lua: bool,
        tokens: &std::sync::Arc<Vec<Token>>,
    ) -> LayoutJob {
        let style = Style::new(p, font, settings, query, insensitive, whole_words);
        let keywords = lsl_keywords::generation();
        if self.style.as_ref() != Some(&style) || self.job.text != source || self.keywords != keywords || self.lua != lua {
            let incremental = if query.is_empty() && self.keywords == keywords && self.lua == lua {
                self.incremental_job(source, tokens, &style)
            } else {
                None
            };
            self.keywords = keywords;
            self.lua = lua;
            if let Some(job) = incremental {
                self.colors = Vec::new();
                self.matches = Vec::new();
                self.job = job;
                self.prev_tokens = Some(tokens.clone());
                self.style = Some(style);
            } else {
                let mut job = LayoutJob {
                    text: source.into(),
                    ..Default::default()
                };
                // LSL's <r, g, b> literals; SLua writes vector(…) calls
                self.colors = if lua { Vec::new() } else { color_literals(source, tokens) };
                job.sections = sections_for_tokens(tokens, &style);
                self.matches = if query.is_empty() {
                    Vec::new()
                } else {
                    super::editing::matches_filtered(source, query, insensitive, whole_words)
                };
                if !query.is_empty() {
                    let boundaries: Vec<_> = source.char_indices().map(|(i, _)| i).chain([source.len()]).collect();
                    let mut highlights = self.matches.iter().map(|r| boundaries[r.start]..boundaries[r.end]).peekable();
                    let mut sections = Vec::new();
                    for section in job.sections.drain(..) {
                        let mut start = section.byte_range.start.0;
                        let end = section.byte_range.end.0;
                        while start < end {
                            while highlights.peek().is_some_and(|r| r.end <= start) {
                                highlights.next();
                            }
                            let mut format = section.format.clone();
                            let limit = if let Some(range) = highlights.peek() {
                                if range.start <= start {
                                    format.background = style.highlight;
                                    end.min(range.end)
                                } else {
                                    end.min(range.start)
                                }
                            } else {
                                end
                            };
                            sections.push(LayoutSection {
                                leading_space: 0.0,
                                byte_range: start.into()..limit.into(),
                                format,
                            });
                            start = limit;
                        }
                    }
                    job.sections = sections;
                }
                color_spacing(&mut job, &self.colors);
                self.job = job;
                self.prev_tokens = Some(tokens.clone());
                self.style = Some(style);
            }
        }
        self.job.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    #[test]
    fn overview_preserves_lines_indentation_and_syntax_colors() {
        let lines = overview_lines("// comment\n\tinteger n = 1;\n\n", false, 4);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].1, ColorRole::Comment);
        assert_eq!(lines[1].0, Some((4, 18)));
        assert_eq!(lines[1].1, ColorRole::Type);
        assert_eq!(lines[2].0, None);
        assert_eq!(overview_lines("-- comment", true, 4)[0].1, ColorRole::Comment);
        // mixed tabs and spaces follow the same next-stop columns at any width
        assert_eq!(overview_lines("a\tb", false, 8)[0].0, Some((0, 9)));
        assert_eq!(overview_lines("a\tb", false, 2)[0].0, Some((0, 3)));
        assert_eq!(overview_lines(" \tc", false, 4)[0].0, Some((4, 5)));
        assert_eq!(
            overview_lines(" a\tb", false, 4)[0].0,
            Some((1, 5)),
            "the right end expands tabs from the line start"
        );
    }

    #[test]
    fn detects_only_literal_rgb_vectors_including_endpoints_and_numeric_notation() {
        let source = "// éあ <0,1,0>\nstring s = \"<1,0,0>\"; /* <0,0,1> */\nvector a = <0, 1, .5>; vector b = <+0.1, 1e-1, -0.0>; vector c = <0x0, 0X1, 1.>;\nvector d = <0.25, /*green*/ .75,\n 1>;";
        let colors = color_literals(source, &tokens(source, false));
        assert_eq!(
            colors.iter().map(|c| c.rgb).collect::<Vec<_>>(),
            [[0.0, 1.0, 0.5], [0.1, 0.1, -0.0], [0.0, 1.0, 1.0], [0.25, 0.75, 1.0]]
        );
        for color in colors {
            assert!(source[color.bytes].starts_with('<'));
        }
        for literal in [
            "<-0.1,0,0>",
            "<1.000000001,0,0>",
            "<2,0,0>",
            "<1e999,0,0>",
            "<a,0,0>",
            "<0+1,0,0>",
            "<0,0,0,1>",
            "<0,0>",
            "<0,0,>",
            "<0,0,0.5foo>",
            "#define COLOR <0,1,0>",
        ] {
            assert!(color_literals(literal, &tokens(literal, false)).is_empty(), "{literal}");
        }
    }

    #[test]
    fn cached_find_matches_refresh_and_reject_stale_inputs() {
        let mut highlighter = Highlighter::default();
        let palette = Theme::default().palette();
        let font = FontId::monospace(14.0);
        let settings = ScriptSettings::default();
        let source = "hi hi_there hi";

        highlighter.custom(source, &palette, font.clone(), &settings, "hi", false, true, false);

        assert_eq!(highlighter.matches_for(source, "hi", false, true), Some(&[0..2, 12..14][..]));
        assert!(highlighter.matches_for("hi hi_there", "hi", false, true).is_none());
        assert!(highlighter.matches_for(source, "there", false, true).is_none());
        assert!(highlighter.matches_for(source, "hi", true, true).is_none());
        assert!(highlighter.matches_for(source, "hi", false, false).is_none());

        highlighter.custom(source, &palette, font.clone(), &settings, "hi", false, false, false);

        assert_eq!(highlighter.matches_for(source, "hi", false, false), Some(&[0..2, 3..5, 12..14][..]));
        assert!(highlighter.matches_for(source, "hi", false, true).is_none());

        highlighter.custom("hi", &palette, font, &settings, "hi", false, true, false);

        assert_eq!(
            highlighter.matches_for("hi", "hi", false, true),
            Some(std::slice::from_ref(&(0..2)))
        );
        assert!(highlighter.matches_for(source, "hi", false, true).is_none());
    }

    #[test]
    fn incremental_job_matches_full_build_after_edits() {
        let palette = Theme::default().palette();
        let font = FontId::monospace(14.0);
        let settings = ScriptSettings::default();
        let build = |sources: &[&str]| {
            let mut highlighter = Highlighter::default();
            let mut job = None;
            for source in sources {
                job = Some(highlighter.custom(source, &palette, font.clone(), &settings, "", false, false, false));
            }
            job.expect("a source was built")
        };
        let base = "integer touches = 0;\ndefault { touch_start(integer total) { touches += total; llSay(PUBLIC_CHANNEL, \"hi\"); } }\n";
        let inserted_start = format!("// note\n{base}");
        let inserted_middle = base.replace("touches +=", "touches += 1 +");
        let deleted_middle = base.replace("llSay(PUBLIC_CHANNEL, \"hi\"); ", "");
        let replaced_same_len = base.replace("touches += total", "touches += count");
        let edited_string = base.replace("\"hi\"", "\"hello\"");
        // Spliced jobs may keep adjacent same-format sections split at
        // the splice boundaries; merging those back must match exactly.
        let normalize = |sections: &[LayoutSection]| {
            let mut merged: Vec<LayoutSection> = Vec::new();
            for section in sections {
                if let Some(last) = merged
                    .last_mut()
                    .filter(|last| last.format == section.format && section.leading_space == 0.0)
                {
                    last.byte_range.end = section.byte_range.end;
                } else {
                    merged.push(section.clone());
                }
            }
            merged
        };
        for edited in [
            &inserted_start,
            &inserted_middle,
            &deleted_middle,
            &replaced_same_len,
            &edited_string,
        ] {
            let incremental = build(&[base, edited]);
            let fresh = build(&[edited]);
            assert_eq!(incremental.text, fresh.text, "job text after editing to {edited:?}");
            assert_eq!(
                normalize(&incremental.sections),
                normalize(&fresh.sections),
                "sections after editing to {edited:?}"
            );
        }
        // Sequential edits keep splicing against the previous job.
        let sequential = build(&[base, &inserted_middle, &edited_string]);
        let fresh = build(&[&edited_string]);
        assert_eq!(
            normalize(&sequential.sections),
            normalize(&fresh.sections),
            "sections after sequential edits"
        );
        // A colour literal anywhere keeps its spacing (full build).
        let coloured = "vector a = <0, 1, .5>;\ninteger touches = 0;\n";
        let coloured_edited = format!("{coloured}touches = 2;\n");
        let incremental = build(&[coloured, &coloured_edited]);
        let fresh = build(&[&coloured_edited]);
        assert_eq!(incremental.sections, fresh.sections, "sections with a colour literal");
    }

    #[test]
    fn whole_word_search_highlights_only_complete_word_sections() {
        let source = "This hi high hi_there";
        let mut highlighter = Highlighter::default();
        let job = highlighter.custom(
            source,
            &Theme::default().palette(),
            FontId::monospace(14.0),
            &ScriptSettings::default(),
            "hi",
            true,
            true,
            false,
        );
        let highlight = Theme::default().palette().amber.gamma_multiply(0.3);
        let marks: Vec<_> = job
            .sections
            .iter()
            .filter(|section| section.format.background == highlight)
            .map(|section| section.byte_range.start.0..section.byte_range.end.0)
            .collect();
        assert_eq!(marks, vec![5..7]);
    }

    #[test]
    fn swatch_spacing_keeps_source_and_character_ranges_with_search_highlights() {
        let source = "vector c = <0,1,0>; vector d = <1,0,0>;";
        let mut highlighter = Highlighter::default();
        let job = highlighter.custom(
            source,
            &Theme::default().palette(),
            FontId::monospace(14.0),
            &ScriptSettings::default(),
            "0",
            false,
            false,
            false,
        );
        assert_eq!(job.text, source);
        assert_eq!(highlighter.colors.len(), 2);
        let spaces: Vec<_> = job.sections.iter().filter(|s| s.leading_space != 0.0).collect();
        assert_eq!(spaces.len(), 2);
        for section in spaces {
            assert_eq!(&source[section.byte_range.start.0..section.byte_range.start.0 + 1], "<");
        }
    }

    fn lex(source: &str) -> Vec<(&str, Kind)> {
        lex_as(source, false)
    }

    fn lex_as(source: &str, lua: bool) -> Vec<(&str, Kind)> {
        let tokens = tokens(source, lua);
        let mut cursor = 0;
        for token in &tokens {
            assert_eq!(token.bytes.start, cursor);
            cursor = token.bytes.end;
        }
        assert_eq!(cursor, source.len());
        tokens.into_iter().map(|t| (&source[t.bytes], t.kind)).collect()
    }

    #[test]
    fn slua_reads_library_names_lua_comments_and_strings() {
        let source = "local n = 0x_ff --[[ block\n]] -- line\n\
            function greet(who) ll.Say(0, `hi {who}` .. 'x' .. [==[long]] ]==]) end\n\
            if n then foo.bar(1_000.5e2) end";
        let parsed = lex_as(source, true);
        for (text, kind) in [
            ("local", Kind::Keyword),
            ("function", Kind::Keyword),
            ("end", Kind::Keyword),
            ("0x_ff", Kind::Number),
            ("1_000.5e2", Kind::Float),
            ("--[[ block\n]]", Kind::Comment),
            ("-- line", Kind::Comment),
            ("ll.Say", Kind::Function),
            ("greet", Kind::Function),
            ("`hi {who}`", Kind::String),
            ("'x'", Kind::String),
            ("[==[long]] ]==]", Kind::String),
            ("foo", Kind::Variable),
            ("bar", Kind::Function),
            ("who", Kind::Variable),
        ] {
            assert!(parsed.contains(&(text, kind)), "{text}: {parsed:?}");
        }
        // the same words in LSL are not Lua's
        assert!(lex("ll.Say(0, x)").contains(&("ll", Kind::Variable)));
        assert_eq!(keyword("local", false), None);
        // unclosed: a quote stops at its line, a long bracket at the end
        assert!(lex_as("x = 'open\ny", true).contains(&("'open", Kind::String)));
        assert!(lex_as("--[[ open", true).contains(&("--[[ open", Kind::Comment)));
        assert!(lex_as("a[1]", true).contains(&("[", Kind::Plain)));
    }

    #[test]
    fn lsl_roles_include_custom_functions_and_do_not_guess_uppercase_constants() {
        let source = "integer COUNT = 1; string greet(key who) { return llKey2Name(who); } \
            default { touch_start(integer n) { if (n) llSay(PUBLIC_CHANNEL, greet /* call */ (NULL_KEY)); } }";
        let parsed = lex(source);
        for (text, kind) in [
            ("integer", Kind::Type),
            ("COUNT", Kind::Variable),
            ("who", Kind::Variable),
            ("greet", Kind::Function),
            ("llKey2Name", Kind::Function),
            ("llSay", Kind::Function),
            ("touch_start", Kind::Event),
            ("if", Kind::Keyword),
            ("return", Kind::Keyword),
            ("default", Kind::Section),
            ("PUBLIC_CHANNEL", Kind::Constant),
            ("NULL_KEY", Kind::StringConstant),
        ] {
            assert!(parsed.contains(&(text, kind)), "{text}: {parsed:?}");
            assert!(parsed.iter().filter(|(t, _)| *t == text).all(|(_, k)| *k == kind));
        }
        assert_eq!(keyword("llsay", false), None);
        assert_eq!(keyword("rotation", false), Some(Kind::Type));
        assert_eq!(keyword("ALL_SIDES", false), Some(Kind::Constant));
        assert_eq!(keyword("timer", false), Some(Kind::Event));
    }

    #[test]
    fn strings_escapes_and_comments_protect_keyword_lookalikes() {
        let source = "\"é\\\" llSay // not a comment\\\\\" /* if \" */ // integer\r\nname";
        assert_eq!(
            lex(source),
            vec![
                ("\"é\\\" llSay // not a comment\\\\\"", Kind::String),
                (" ", Kind::Plain),
                ("/* if \" */", Kind::Comment),
                (" ", Kind::Plain),
                ("// integer\r", Kind::Comment),
                ("\n", Kind::Plain),
                ("name", Kind::Variable),
            ]
        );
    }

    #[test]
    fn incomplete_input_and_utf8_keep_every_source_byte() {
        for source in [
            "",
            "\r\n\t",
            "/* 未完 é",
            "\"unfinished\\",
            "// ©\n\"世界\"",
            "élève += 1; 🐺",
            "foo /*unfinished",
        ] {
            lex(source);
        }
        assert_eq!(lex("/* 未完 é"), vec![("/* 未完 é", Kind::Comment)]);
        assert_eq!(lex("\"unfinished\\"), vec![("\"unfinished\\", Kind::String)]);
    }

    #[test]
    fn numeric_literals_do_not_consume_arithmetic_operators() {
        let parsed = lex("0xFF+1 .5 -1.25e-3 2E+4 3e 4.0-2");
        let numbers: Vec<_> = parsed
            .iter()
            .filter(|(_, k)| matches!(k, Kind::Number | Kind::Float))
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(numbers, ["0xFF", "1", ".5", "1.25e-3", "2E+4", "3", "4.0", "2"]);
        assert!(parsed.contains(&("+", Kind::Plain)));
        assert!(parsed.contains(&("-", Kind::Plain)));
        assert!(parsed.contains(&("e", Kind::Variable)));
        assert!(parsed.contains(&("1.25e-3", Kind::Float)));
        assert!(parsed.contains(&("0xFF", Kind::Number)));
    }

    #[test]
    fn state_names_and_jump_labels_have_section_colors() {
        for (text, kind) in lex("state /* next */ awake; jump done; @done; state awake { timer() {} }") {
            if matches!(text, "awake" | "done") {
                assert_eq!(kind, Kind::Section);
            }
        }
    }

    #[test]
    fn layout_preserves_text_and_refreshes_for_source_skin_and_font_changes() {
        let mut highlighter = Highlighter::default();
        let mut palette = Theme::default().palette();
        let source = "integer count = 0; // é\r\nllSay(0, \"Bonjour\");";
        let font = FontId::monospace(14.0);
        let job = highlighter.layout(source, &palette, font.clone());
        assert_eq!(job.text, source);
        assert_eq!(job.sections.first().expect("type").format.color, palette.rose);
        assert_eq!(job, highlighter.layout(source, &palette, font.clone()));
        palette.rose = palette.teal;
        let recolored = highlighter.layout(source, &palette, font);
        assert_eq!(recolored.sections[0].format.color, palette.teal);
        assert_eq!(recolored.text, source);
        let resized = highlighter.layout("float delay;", &palette, FontId::monospace(18.0));
        assert_eq!(resized.text, "float delay;");
        assert!(resized.sections.iter().all(|s| s.format.font_id.size == 18.0));
        assert!(resized.sections.iter().any(|s| s.format.color == palette.indigo_light));
    }
}
