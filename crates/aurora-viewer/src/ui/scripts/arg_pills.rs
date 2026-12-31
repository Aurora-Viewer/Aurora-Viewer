//! Written from scratch for this editor: the parameter name shown as a
//! small pill before each call argument. Pills are layout-only; the source
//! text, caret and copy results never change.

use super::{
    reference,
    syntax::{ColorLiteral, Lex, Lexed},
};
use crate::theme::Palette;
use egui::{
    Pos2, Rect, Vec2,
    text::{LayoutJob, LayoutSection},
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

/// Points added on each side of a pill's word.
pub(super) const SIDE_PAD: f32 = 5.0;
/// Points left empty after a pill, before the argument itself.
pub(super) const TAIL_GAP: f32 = 4.0;

/// One argument's pill: where it anchors, and (once measured) its size.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tag {
    /// Byte offset of the argument's first content character.
    pub at: usize,
    /// The same offset counted in characters, for galley glyphs.
    pub char_at: usize,
    /// Shared: shifting tags onto edited text clones tags by the
    /// thousand, and the name is the only allocating field.
    pub name: std::sync::Arc<str>,
    /// Width of the painted face; 0 until measured.
    pub face: f32,
    /// Reserved layout width: the face plus the gap after it.
    pub room: f32,
}

fn face_for(word: f32) -> f32 {
    word + 2.0 * SIDE_PAD
}

fn room_for(word: f32) -> f32 {
    face_for(word) + TAIL_GAP
}

/// The pill font for an editor font: a little smaller, never below 8pt.
pub(super) fn pill_font(editor: &egui::FontId) -> egui::FontId {
    egui::FontId::new((editor.size - 2.0).max(8.0), editor.family.clone())
}

/// Tags cached for one laid-out text, so only an edit rebuilds them.
#[derive(Clone)]
pub(super) struct TagCache {
    text: String,
    lua: bool,
    font: egui::FontId,
    generation: u64,
    /// Pixels per point the widths were measured at: a display-scale change
    /// reinstalls the font faces without changing the `FontId`.
    scale: u32,
    /// Frame the widths were measured in, against the frame the active
    /// fonts were installed in (`fonts::installed_at`).
    measured_at: u64,
    tags: Vec<Tag>,
    ready: bool,
}

impl Default for TagCache {
    fn default() -> Self {
        Self {
            text: String::new(),
            lua: false,
            font: egui::FontId::monospace(13.0),
            generation: 0,
            scale: 0,
            measured_at: 0,
            tags: Vec::new(),
            ready: false,
        }
    }
}

impl TagCache {
    /// The tags for `source`, rebuilt only when the key changes. `measure`
    /// returns a name's width in points. A measurement from the very frame
    /// the fonts were installed in is not trusted (it may predate them) and
    /// is redone on the next frame, as in `balance_gains::digit_cell`.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve(
        &mut self,
        source: &str,
        lua: bool,
        font: &egui::FontId,
        generation: u64,
        scale: u32,
        frame: u64,
        installed_at: Option<u64>,
        measure: &mut dyn FnMut(&str) -> f32,
    ) -> &[Tag] {
        self.resolve_shared(source, lua, font, generation, scale, frame, installed_at, measure, None)
    }

    /// [`Self::resolve`] over tokens already lexed (the shared
    /// tokenization), for the editor's layouter.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_shared(
        &mut self,
        source: &str,
        lua: bool,
        font: &egui::FontId,
        generation: u64,
        scale: u32,
        frame: u64,
        installed_at: Option<u64>,
        measure: &mut dyn FnMut(&str) -> f32,
        shared: Option<&[super::syntax::Token]>,
    ) -> &[Tag] {
        if self.is_fresh(source, lua, font, generation, scale, installed_at) {
            return &self.tags;
        }
        let tags = match shared {
            Some(tokens) => scan_tags_tokens(source, lua, tokens),
            None => scan_tags(source, lua),
        };
        self.adopt(tags, source, lua, font, generation, scale, frame, measure);
        &self.tags
    }

    /// Whether the cached tags belong to this key (the freshness
    /// rule of `resolve`), without measuring anything.
    pub(super) fn is_fresh(
        &self,
        source: &str,
        lua: bool,
        font: &egui::FontId,
        generation: u64,
        scale: u32,
        installed_at: Option<u64>,
    ) -> bool {
        self.ready
            && self.text == source
            && self.lua == lua
            && self.font == *font
            && self.generation == generation
            && self.scale == scale
            && installed_at.is_none_or(|at| self.measured_at > at)
    }

    /// Store `tags` (scanned elsewhere, e.g. on the index worker) as
    /// this cache's, measuring their faces now.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn adopt(
        &mut self,
        mut tags: Vec<Tag>,
        source: &str,
        lua: bool,
        font: &egui::FontId,
        generation: u64,
        scale: u32,
        frame: u64,
        measure: &mut dyn FnMut(&str) -> f32,
    ) {
        for tag in &mut tags {
            let word = measure(&tag.name);
            tag.face = face_for(word);
            tag.room = room_for(word);
        }
        self.text = source.to_owned();
        self.lua = lua;
        self.font = font.clone();
        self.generation = generation;
        self.scale = scale;
        self.measured_at = frame;
        self.tags = tags;
        self.ready = true;
    }

    /// The cached tags when they belong to `source` in this language
    /// and font face, else none. (Generation and scale need no check
    /// here: the layouter re-resolves against them earlier in the
    /// frame, so a cache it left behind is current by construction.)
    pub(super) fn cached(&self, source: &str, lua: bool, font: &egui::FontId) -> &[Tag] {
        if self.ready && self.text == source && self.lua == lua && self.font == *font {
            &self.tags
        } else {
            &[]
        }
    }

    /// The cached tags carried onto `new_text` by the edit that
    /// separates it from the cached text: tags before the edit keep
    /// their anchors, tags after it shift by the edit's byte/char
    /// delta, tags inside it are dropped. While a background rescan
    /// is in flight this keeps the previous pills painted (a frame
    /// or two behind at the edit site) instead of blinking them out
    /// and back in on every keystroke.
    pub(super) fn adjusted(&self, new_text: &str) -> Vec<Tag> {
        if !self.ready || self.text == new_text {
            return self.tags.clone();
        }
        let old = &self.text;
        // Chunked compares: the whole-text scans below are slice
        // equality (memcmp), not per-byte iterators.
        // Byte slices, not str chunks: a 32-byte boundary can split
        // a multi-byte character (the alignment loops below trim
        // the result back to a char boundary).
        let common = |a: &str, b: &str| {
            let (a, b) = (a.as_bytes(), b.as_bytes());
            let mut n = 0;
            while n + 32 <= a.len().min(b.len()) && a[n..n + 32] == b[n..n + 32] {
                n += 32;
            }
            n += a[n..].iter().zip(&b[n..]).take_while(|(x, y)| x == y).count();
            n
        };
        let mut prefix = common(old, new_text);
        while !new_text.is_char_boundary(prefix) {
            prefix -= 1;
        }
        let room = old.len().min(new_text.len()) - prefix;
        let mut suffix = 0usize;
        while suffix + 32 <= room
            && old.as_bytes()[old.len() - suffix - 32..old.len() - suffix]
                == new_text.as_bytes()[new_text.len() - suffix - 32..new_text.len() - suffix]
        {
            suffix += 32;
        }
        while suffix < room && old.as_bytes()[old.len() - 1 - suffix] == new_text.as_bytes()[new_text.len() - 1 - suffix] {
            suffix += 1;
        }
        while suffix > 0 && !new_text.is_char_boundary(new_text.len() - suffix) {
            suffix -= 1;
        }
        let old_mid_end = old.len() - suffix;
        let new_mid_end = new_text.len() - suffix;
        let byte_delta = new_mid_end as isize - old_mid_end as isize;
        // Char delta by codepoint starts (non-continuation bytes),
        // cheaper than decoding every char in the changed region.
        let char_count = |s: &str| s.bytes().filter(|b| b & 0xC0 != 0x80).count();
        let char_delta = char_count(&new_text[prefix..new_mid_end]) as isize - char_count(&old[prefix..old_mid_end]) as isize;
        self.tags
            .iter()
            .filter_map(|tag| {
                if tag.at < prefix {
                    Some(tag.clone())
                } else if tag.at >= old_mid_end {
                    let mut shifted = tag.clone();
                    shifted.at = tag.at.checked_add_signed(byte_delta)?;
                    shifted.char_at = tag.char_at.checked_add_signed(char_delta)?;
                    Some(shifted)
                } else {
                    None
                }
            })
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bracket {
    Round,
    Square,
    Curly,
    Angle,
}

fn opener_of(text: &str, lua: bool) -> Option<Bracket> {
    match text {
        "(" => Some(Bracket::Round),
        "[" => Some(Bracket::Square),
        "{" => Some(Bracket::Curly),
        "<" if !lua => Some(Bracket::Angle),
        _ => None,
    }
}

fn closer_of(text: &str, lua: bool) -> Option<Bracket> {
    match text {
        ")" => Some(Bracket::Round),
        "]" => Some(Bracket::Square),
        "}" => Some(Bracket::Curly),
        ">" if !lua => Some(Bracket::Angle),
        _ => None,
    }
}

/// Code tokens only (words, atoms, punctuation), indexed by code position.
struct Scan<'a> {
    src: &'a str,
    lex: &'a [Lexed],
    code: &'a [usize],
    lua: bool,
    /// Luau block spans (start, end) by code position, and the function
    /// bodies among them; filled in by `lua_spans` for a Lua scan.
    blocks: Vec<(usize, usize)>,
    functions: Vec<(usize, usize)>,
    /// Whether each `<` code position opens a vector literal, classified
    /// once in a forward pass by `angle_openers`.
    angle_open: Vec<bool>,
}

/// Which `<` tokens open a vector literal, in one forward pass. In LSL a
/// `<` opens a literal only where a value is expected; after a value it
/// compares. A run of `<` shares one classification: each follows its
/// predecessor, so a `<<` shift after a value opens nothing while nested
/// literals (`<<1, 2, 3>, ...>`) keep opening.
fn angle_openers(src: &str, lex: &[Lexed], code: &[usize], lua: bool) -> Vec<bool> {
    let mut open = vec![false; code.len()];
    if lua {
        return open;
    }
    let text = |cp: usize| &src[lex[code[cp]].bytes.clone()];
    for cp in 0..code.len() {
        if text(cp) != "<" {
            continue;
        }
        open[cp] = if cp == 0 {
            true
        } else if text(cp - 1) == "<" {
            open[cp - 1]
        } else {
            let prev = code[cp - 1];
            let ends_value = match lex[prev].kind {
                Lex::Atom => true,
                Lex::Punct => matches!(&src[lex[prev].bytes.clone()], ")" | "]" | "}"),
                Lex::Word => &src[lex[prev].bytes.clone()] != "return",
                _ => false,
            };
            !ends_value
        };
    }
    open
}

impl Scan<'_> {
    fn text(&self, cp: usize) -> &str {
        let token = &self.lex[self.code[cp]];
        &self.src[token.bytes.clone()]
    }

    fn punct(&self, cp: usize, want: &str) -> bool {
        self.code
            .get(cp)
            .is_some_and(|&ti| self.lex[ti].kind == Lex::Punct && self.text(cp) == want)
    }

    fn word(&self, cp: usize) -> Option<&str> {
        self.code
            .get(cp)
            .filter(|&&ti| self.lex[ti].kind == Lex::Word)
            .map(|&ti| &self.src[self.lex[ti].bytes.clone()])
    }

    /// The member name at `cp`: its text, its last code position, and the
    /// separator before its last part (`:` for a Lua method).
    fn member(&self, cp: usize) -> (String, usize, Option<char>) {
        let mut name = self.word(cp).unwrap_or_default().to_owned();
        let mut at = cp;
        let mut sep = None;
        while (self.punct(at + 1, ".") || self.punct(at + 1, ":")) && self.word(at + 2).is_some() {
            let next = if self.punct(at + 1, ".") { '.' } else { ':' };
            name.push(next);
            name.push_str(self.word(at + 2).unwrap_or_default());
            sep = Some(next);
            at += 2;
        }
        (name, at, sep)
    }

    /// The bracket a punctuation token opens, if any. In LSL a `<` opens a
    /// literal only where a value is expected; after a value it compares.
    fn opener_at(&self, cp: usize) -> Option<Bracket> {
        if self.text(cp) == "<" && !self.lua {
            return self.angle_open[cp].then_some(Bracket::Angle);
        }
        opener_of(self.text(cp), self.lua)
    }

    fn pairs(&self) -> HashMap<usize, usize> {
        let mut map = HashMap::new();
        let mut stack: Vec<(usize, Bracket)> = Vec::new();
        for cp in 0..self.code.len() {
            if self.lex[self.code[cp]].kind != Lex::Punct {
                continue;
            }
            let text = self.text(cp);
            if let Some(bracket) = self.opener_at(cp) {
                stack.push((cp, bracket));
            } else if let Some(bracket) = closer_of(text, self.lua)
                && let Some(pos) = stack.iter().rposition(|&(_, open)| open == bracket)
            {
                let open = stack[pos].0;
                stack.truncate(pos);
                map.insert(open, cp);
                map.insert(cp, open);
            }
        }
        map
    }

    /// The argument segments between a bracket pair, as code positions,
    /// split at top-level commas. A comma inside a Luau function body that
    /// starts within this pair belongs to that body, not to this call.
    fn segments(&self, open: usize, close: usize) -> Vec<Vec<usize>> {
        let mut out: Vec<Vec<usize>> = vec![Vec::new()];
        let mut depth: Vec<Bracket> = Vec::new();
        for cp in (open + 1)..close {
            if self.lex[self.code[cp]].kind == Lex::Punct {
                let text = self.text(cp);
                if let Some(bracket) = self.opener_at(cp) {
                    depth.push(bracket);
                } else if let Some(bracket) = closer_of(text, self.lua) {
                    if let Some(pos) = depth.iter().rposition(|&open| open == bracket) {
                        depth.truncate(pos);
                    }
                } else if text == ","
                    && depth.is_empty()
                    && !self.functions.iter().any(|&(start, end)| start > open && start < cp && cp < end)
                {
                    out.push(Vec::new());
                    continue;
                }
            }
            out.last_mut().expect("one segment").push(cp);
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpanKind {
    Function,
    Plain,
    If,
    /// A Luau if-expression: opened by `if` in value position, ended by
    /// its own `else` (or by the enclosing block's end), never by `end`.
    ExprIf,
    ForWhile,
    Repeat,
}

/// Whether an `if` at `cp` opens a statement block, as opposed to a Luau
/// if-expression (`local x = if c then a else b`), which has no `end`.
/// An expression stands where a value is expected; a statement follows a
/// completed statement or opens a branch.
fn if_is_statement(scan: &Scan<'_>, cp: usize, enclosing: Option<SpanKind>) -> bool {
    if cp == 0 {
        return true;
    }
    // After `then`/`else` a nested conditional takes the enclosing
    // conditional's kind: an expression inside an expression's branch,
    // a statement inside a statement's branch.
    if matches!(scan.word(cp - 1), Some("then" | "else")) {
        return enclosing != Some(SpanKind::ExprIf);
    }
    match scan.lex[scan.code[cp - 1]].kind {
        Lex::Word => !matches!(scan.word(cp - 1), Some("return" | "and" | "or" | "not")),
        Lex::Atom => true,
        Lex::Punct => !matches!(
            scan.text(cp - 1),
            "(" | "[" | "{" | "," | "=" | "+" | "-" | "*" | "/" | "%" | "<" | ">" | "." | ":"
        ),
        _ => true,
    }
}

/// Luau block spans by code position: every `function`/`do`/`if`/`for`/
/// `while`/`repeat` body up to its `end`/`until`, and the function bodies
/// among them. A `for`/`while` body's own `do` opens nothing new. Unclosed
/// blocks run to the end of the source.
fn lua_spans(scan: &Scan<'_>) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    #[derive(Clone, Copy)]
    struct Open {
        kind: SpanKind,
        start: usize,
        saw_do: bool,
        saw_else: bool,
        branch_start: usize,
    }
    fn close(stack: &mut Vec<Open>, at: usize, repeat: bool, spans: &mut Vec<(usize, usize)>, functions: &mut Vec<(usize, usize)>) {
        let found = stack.iter().rposition(|open| {
            if repeat {
                open.kind == SpanKind::Repeat
            } else {
                open.kind != SpanKind::Repeat && open.kind != SpanKind::ExprIf
            }
        });
        if let Some(pos) = found {
            let open = stack[pos];
            stack.truncate(pos);
            if open.kind == SpanKind::If {
                spans.push((open.branch_start, at));
            }
            if open.kind != SpanKind::ExprIf {
                spans.push((open.start, at));
            }
            if open.kind == SpanKind::Function {
                functions.push((open.start, at));
            }
        }
    }
    let mut spans = Vec::new();
    let mut functions = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    for cp in 0..scan.code.len() {
        match scan.word(cp) {
            Some("function") => stack.push(Open {
                kind: SpanKind::Function,
                start: cp,
                saw_do: false,
                saw_else: false,
                branch_start: cp,
            }),
            Some("if") if if_is_statement(scan, cp, stack.last().map(|open| open.kind)) => stack.push(Open {
                kind: SpanKind::If,
                start: cp,
                saw_do: false,
                saw_else: false,
                branch_start: cp,
            }),
            Some("if") => stack.push(Open {
                kind: SpanKind::ExprIf,
                start: cp,
                saw_do: false,
                saw_else: false,
                branch_start: cp,
            }),
            Some("do") => {
                if stack.last().is_some_and(|open| open.kind == SpanKind::ForWhile && !open.saw_do) {
                    stack.last_mut().expect("for/while open").saw_do = true;
                } else {
                    stack.push(Open {
                        kind: SpanKind::Plain,
                        start: cp,
                        saw_do: false,
                        saw_else: false,
                        branch_start: cp,
                    });
                }
            }
            Some("for") | Some("while") => stack.push(Open {
                kind: SpanKind::ForWhile,
                start: cp,
                saw_do: false,
                saw_else: false,
                branch_start: cp,
            }),
            Some("repeat") => stack.push(Open {
                kind: SpanKind::Repeat,
                start: cp,
                saw_do: false,
                saw_else: false,
                branch_start: cp,
            }),
            Some("else") | Some("elseif") => {
                // An `else` after an expression's own `else` belongs to the
                // conditional outside it; drop spent expressions first.
                while stack.last().is_some_and(|open| open.kind == SpanKind::ExprIf && open.saw_else) {
                    stack.pop();
                }
                match stack.last_mut() {
                    Some(top) if top.kind == SpanKind::ExprIf => {
                        if scan.word(cp) == Some("else") {
                            top.saw_else = true;
                        }
                    }
                    Some(top) if top.kind == SpanKind::If => {
                        spans.push((top.branch_start, cp));
                        top.branch_start = cp;
                    }
                    _ => {}
                }
            }
            Some("end") => close(&mut stack, cp, false, &mut spans, &mut functions),
            Some("until") => close(&mut stack, cp, true, &mut spans, &mut functions),
            _ => {}
        }
    }
    for open in stack {
        if open.kind != SpanKind::ExprIf {
            spans.push((open.start, scan.code.len()));
        }
        if open.kind == SpanKind::Function {
            functions.push((open.start, scan.code.len()));
        }
    }
    (spans, functions)
}

struct LocalFn {
    /// The lookup name: canonical dotted form for a Lua method.
    name: String,
    params: Vec<Option<String>>,
    /// A Lua `:` definition, whose written list leaves out the receiver.
    colon: bool,
    /// A Lua `local function`: visible only in its enclosing block.
    local: bool,
    /// Code position of the declaration.
    decl_cp: usize,
    /// Code position where the declaration's scope ends.
    scope_end: usize,
}

fn lsl_names(scan: &Scan<'_>, segs: &[Vec<usize>]) -> Vec<Option<String>> {
    if segs.len() == 1 && segs[0].is_empty() {
        return Vec::new();
    }
    segs.iter()
        .map(|seg| {
            let words: Vec<&str> = seg.iter().filter_map(|&cp| scan.word(cp)).collect();
            // `type name` names the argument; a lone type names nothing.
            (words.len() >= 2).then(|| words[words.len() - 1].to_owned())
        })
        .collect()
}

fn lua_names(scan: &Scan<'_>, segs: &[Vec<usize>]) -> Vec<Option<String>> {
    if segs.len() == 1 && segs[0].is_empty() {
        return Vec::new();
    }
    segs.iter()
        .map(|seg| {
            // The first word is the name; an annotation after it is not.
            // A segment opening with `...` is the varargs, unnamed however
            // it is annotated.
            if seg.first().is_some_and(|&cp| scan.punct(cp, ".")) {
                return None;
            }
            seg.iter().find_map(|&cp| scan.word(cp)).map(str::to_owned)
        })
        .collect()
}

/// The lookup key of a Lua method: the table field, whichever separator
/// the definition or the call used (`M:run` and `M.run` are one field).
fn field_key(name: &str) -> String {
    match name.rfind(':') {
        Some(pos) => format!("{}.{}", &name[..pos], &name[pos + 1..]),
        None => name.to_owned(),
    }
}

/// The script's own declarations, and the token indexes of their opening
/// brackets (whose lists are definitions, never calls).
fn own_functions(scan: &Scan<'_>, pairs: &HashMap<usize, usize>) -> (Vec<LocalFn>, HashSet<usize>) {
    let mut own: Vec<LocalFn> = Vec::new();
    let mut defs: HashSet<usize> = HashSet::new();
    if scan.lua {
        for cp in 0..scan.code.len() {
            if scan.word(cp) != Some("function") || (cp > 0 && (scan.punct(cp - 1, ".") || scan.punct(cp - 1, ":"))) {
                continue;
            }
            if scan.punct(cp + 1, "(") {
                defs.insert(scan.code[cp + 1]);
                continue;
            }
            if scan.word(cp + 1).is_none() {
                continue;
            }
            let (name, last, sep) = scan.member(cp + 1);
            let mut open_at = last + 1;
            // A generic declaration `f<T>(...)`: skip its `<...>` first.
            if scan.punct(open_at, "<") {
                let mut depth = 0i32;
                let mut at = open_at;
                while at < scan.code.len() {
                    if scan.punct(at, "<") {
                        depth += 1;
                    } else if scan.punct(at, ">") {
                        depth -= 1;
                        if depth == 0 {
                            at += 1;
                            break;
                        }
                    }
                    at += 1;
                }
                open_at = at;
            }
            if !scan.punct(open_at, "(") {
                continue;
            }
            defs.insert(scan.code[open_at]);
            if let Some(&close) = pairs.get(&open_at) {
                let params = lua_names(scan, &scan.segments(open_at, close));
                let local = cp > 0 && scan.word(cp - 1) == Some("local");
                let scope_end = scan
                    .blocks
                    .iter()
                    .filter(|&&(start, end)| start < cp && cp < end)
                    .min_by_key(|&&(start, end)| end - start)
                    .map_or(scan.code.len(), |&(_, end)| end);
                own.push(LocalFn {
                    name: field_key(&name),
                    params,
                    colon: sep == Some(':'),
                    local,
                    decl_cp: cp,
                    scope_end,
                });
            }
        }
        return (own, defs);
    }
    for cp in 0..scan.code.len() {
        // A definition stands after the start, `{`, `}` or `;`.
        let after_break = cp == 0 || scan.punct(cp - 1, "{") || scan.punct(cp - 1, "}") || scan.punct(cp - 1, ";");
        if !after_break || scan.word(cp).is_none() {
            continue;
        }
        // `type name(...)` opening a block.
        if scan.word(cp + 1).is_some()
            && scan.punct(cp + 2, "(")
            && let Some(&close) = pairs.get(&(cp + 2))
            && scan.punct(close + 1, "{")
        {
            defs.insert(scan.code[cp + 2]);
            let params = lsl_names(scan, &scan.segments(cp + 2, close));
            if let Some(name) = scan.word(cp + 1) {
                own.push(LocalFn {
                    name: name.to_owned(),
                    params,
                    colon: false,
                    local: false,
                    decl_cp: cp,
                    scope_end: usize::MAX,
                });
            }
            continue;
        }
        // A bare `name(...)` opening a block: an event handler.
        if scan.punct(cp + 1, "(")
            && let Some(&close) = pairs.get(&(cp + 1))
            && scan.punct(close + 1, "{")
        {
            defs.insert(scan.code[cp + 1]);
            let name = scan.word(cp).unwrap_or_default();
            let control = reference::get(name, false).is_some_and(|e| e.group == "controls");
            if !control {
                let params = lsl_names(scan, &scan.segments(cp + 1, close));
                own.push(LocalFn {
                    name: name.to_owned(),
                    params,
                    colon: false,
                    local: false,
                    decl_cp: cp,
                    scope_end: usize::MAX,
                });
            }
        }
    }
    (own, defs)
}

fn split_top(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth: Vec<Bracket> = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        let ch = c.to_string();
        if let Some(bracket) = opener_of(&ch, false) {
            depth.push(bracket);
        } else if let Some(bracket) = closer_of(&ch, false) {
            if let Some(pos) = depth.iter().rposition(|&open| open == bracket) {
                depth.truncate(pos);
            }
        } else if c == ',' && depth.is_empty() {
            out.push(&text[start..i]);
            start = i + 1;
        }
    }
    out.push(&text[start..]);
    out
}

fn ident_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at: Option<usize> = None;
    for (i, c) in text.char_indices() {
        let word_char = c == '_' || c.is_alphanumeric();
        let start_char = c == '_' || c.is_alphabetic();
        match (at, word_char, start_char) {
            (None, _, true) => at = Some(i),
            (Some(_), false, _) => {
                out.push(at.take().expect("word started")..i);
            }
            _ => {}
        }
    }
    if let Some(start) = at {
        out.push(start..text.len());
    }
    out
}

fn type_word(word: &str) -> bool {
    matches!(
        word,
        "integer"
            | "float"
            | "string"
            | "key"
            | "vector"
            | "rotation"
            | "list"
            | "quaternion"
            | "void"
            | "number"
            | "boolean"
            | "thread"
            | "buffer"
            | "uuid"
            | "any"
    )
}

/// A catalog signature's parameter names, one per parameter. The list is
/// the last bracket group: a return type may carry brackets of its own
/// (`() ll.Say(...)`).
fn signature_names(signature: &str) -> Option<Vec<Option<String>>> {
    let close = signature.rfind(')')?;
    let mut open_at = None;
    let mut depth = 0i32;
    for (i, c) in signature[..=close].char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    open_at = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open_at?;
    let inner = &signature[open + 1..close];
    if inner.trim().is_empty() {
        return Some(Vec::new());
    }
    Some(
        split_top(inner)
            .into_iter()
            .map(|seg| {
                let seg = seg.trim();
                if seg.is_empty() || seg.split_whitespace().any(|word| word == "...") {
                    return None;
                }
                let words = ident_ranges(seg);
                let last = words.last().map(|range| &seg[range.clone()])?;
                // A type written alone names nothing.
                if words.len() == 1 && type_word(last) {
                    return None;
                }
                Some(last.to_owned())
            })
            .collect(),
    )
}

/// The Lua declaration a call at `at` binds to: the innermost visible
/// `local` one, else the latest global one, else none.
fn lua_decl<'a>(own: &'a [LocalFn], key: &str, at: usize) -> Option<&'a LocalFn> {
    own.iter()
        .filter(|decl| decl.name == key && decl.local && decl.decl_cp <= at && at <= decl.scope_end)
        .min_by_key(|decl| (decl.scope_end - decl.decl_cp, std::cmp::Reverse(decl.decl_cp)))
        .or_else(|| own.iter().rev().find(|decl| decl.name == key && !decl.local))
}

/// Every pill `source` earns, in call order. Widths stay 0 until measured.
pub(super) fn scan_tags(source: &str, lua: bool) -> Vec<Tag> {
    scan_tags_tokens(source, lua, &super::syntax::tokenize(source, lua))
}

/// [`scan_tags`] over tokens already lexed (the shared tokenization),
/// so the pill scan does not lex the text again.
pub(super) fn scan_tags_tokens(source: &str, lua: bool, tokens: &[super::syntax::Token]) -> Vec<Tag> {
    let lex = super::syntax::lexed_tokens(tokens, source);
    let code: Vec<usize> = lex
        .iter()
        .enumerate()
        .filter(|(_, token)| matches!(token.kind, Lex::Word | Lex::Atom | Lex::Punct))
        .map(|(index, _)| index)
        .collect();
    let mut char_at_token = vec![0usize; lex.len()];
    let mut chars = 0usize;
    for (index, token) in lex.iter().enumerate() {
        char_at_token[index] = chars;
        chars += source[token.bytes.clone()].chars().count();
    }
    let mut scan = Scan {
        src: source,
        lex: &lex,
        code: &code,
        lua,
        blocks: Vec::new(),
        functions: Vec::new(),
        angle_open: angle_openers(source, &lex, &code, lua),
    };
    if lua {
        let (blocks, functions) = lua_spans(&scan);
        scan.blocks = blocks;
        scan.functions = functions;
    }
    let pairs = scan.pairs();
    let (own, defs) = own_functions(&scan, &pairs);
    let mut memo: HashMap<String, Option<Vec<Option<String>>>> = HashMap::new();
    let mut tags = Vec::new();
    for cp in 0..code.len() {
        // A word after `.`/`..`/`:` continues a name or concatenation; only
        // a single dot (or a colon) makes this word a continuation.
        let continuation = cp > 0 && (scan.punct(cp - 1, ":") || (scan.punct(cp - 1, ".") && !(cp >= 2 && scan.punct(cp - 2, "."))));
        if scan.word(cp).is_none() || continuation {
            continue;
        }
        let (name, last, sep) = scan.member(cp);
        let open = last + 1;
        if !scan.punct(open, "(") || defs.contains(&code[open]) {
            continue;
        }
        let Some(&close) = pairs.get(&open) else {
            continue;
        };
        let declared = if lua {
            lua_decl(&own, &field_key(&name), cp)
        } else {
            own.iter().rev().find(|decl| decl.name == name)
        };
        let params = if let Some(local) = declared {
            let mut resolved = local.params.clone();
            // A dotted call of a `:` definition passes the receiver first;
            // a colon call of a `.` definition spends its first written
            // parameter on the implicit receiver.
            if local.colon && sep != Some(':') {
                resolved.insert(0, None);
            } else if !local.colon && sep == Some(':') && !resolved.is_empty() {
                resolved.remove(0);
            }
            Some(resolved)
        } else if let Some(entry) = reference::get(&name, lua).filter(|e| e.group == "functions") {
            memo.entry(name).or_insert_with(|| signature_names(&entry.signature)).clone()
        } else {
            None
        };
        let Some(params) = params else {
            continue;
        };
        for (index, seg) in scan.segments(open, close).iter().enumerate() {
            let Some(Some(param)) = params.get(index) else {
                continue;
            };
            let Some(&first) = seg.first() else {
                continue;
            };
            let token = code[first];
            tags.push(Tag {
                at: lex[token].bytes.start,
                char_at: char_at_token[token],
                name: param.clone().into(),
                face: 0.0,
                room: 0.0,
            });
        }
    }
    tags
}

/// Adds each mark's width as leading space on the section starting at its
/// byte, on top of any space already there (a colour swatch's room).
pub(super) fn reserve_room(job: &mut LayoutJob, marks: &[(usize, f32)]) {
    if marks.is_empty() {
        return;
    }
    // Marks arrive in tag order (already by position); sort only when
    // a caller hands them over unordered, then merge equal positions.
    let mut owned: Vec<(usize, f32)> = Vec::with_capacity(marks.len());
    if marks.windows(2).all(|w| w[0].0 <= w[1].0) {
        for &(at, room) in marks {
            if let Some(last) = owned.last_mut().filter(|last| last.0 == at) {
                last.1 += room;
            } else {
                owned.push((at, room));
            }
        }
    } else {
        let mut sorted = marks.to_vec();
        sorted.sort_by_key(|mark| mark.0);
        for (at, room) in sorted {
            if let Some(last) = owned.last_mut().filter(|last| last.0 == at) {
                last.1 += room;
            } else {
                owned.push((at, room));
            }
        }
    }
    let mut pending = owned.iter().peekable();
    let mut sections = Vec::with_capacity(job.sections.len() + owned.len());
    for section in job.sections.drain(..) {
        let orig = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        match pending.peek() {
            // No mark falls in [orig, end): the section moves as-is.
            Some(&(at, _)) if *at >= end => sections.push(section),
            _ => {
                let mut start = orig;
                while start < end {
                    while pending.peek().is_some_and(|mark| mark.0 < start) {
                        pending.next();
                    }
                    let mut leading = if start == orig { section.leading_space } else { 0.0 };
                    if pending.peek().is_some_and(|mark| mark.0 == start) {
                        leading += pending.next().expect("mark at start").1;
                    }
                    let limit = pending.peek().map_or(end, |mark| end.min(mark.0));
                    sections.push(LayoutSection {
                        leading_space: leading,
                        byte_range: start.into()..limit.into(),
                        format: section.format.clone(),
                    });
                    start = limit;
                }
            }
        }
    }
    job.sections = sections;
}

/// Each row's first character index, built once per galley so finding a
/// pill's row is a binary search instead of a fresh scan per tag.
pub(super) fn row_starts(galley: &egui::Galley) -> Vec<usize> {
    let mut starts = Vec::with_capacity(galley.rows.len());
    let mut at = 0usize;
    for row in &galley.rows {
        starts.push(at);
        at += row.glyphs.len();
        if row.ends_with_newline {
            at += 1;
        }
    }
    starts
}

/// The pill's frame for the glyph at `char_at`, or None when that character
/// has no glyph (a newline, a folded row) or no room stands for it.
///
/// An argument its own room wrapped onto the next row keeps no room there;
/// its pill then stands in the empty space at the previous row's end, when
/// the face fits there without covering that row's text.
#[cfg(test)]
pub(super) fn pill_rect(galley: &egui::Galley, origin: Pos2, char_at: usize, face: f32, clear: f32) -> Option<Rect> {
    let starts = row_starts(galley);
    pill_rect_at(galley, origin, char_at, face, clear, &starts)
}

fn pill_rect_at(galley: &egui::Galley, origin: Pos2, char_at: usize, face: f32, clear: f32, starts: &[usize]) -> Option<Rect> {
    if face <= 0.0 {
        return None;
    }
    let idx = starts.partition_point(|&start| start <= char_at).checked_sub(1)?;
    let (row, at) = (galley.rows.get(idx)?, starts[idx]);
    if char_at >= at + row.glyphs.len() {
        return None;
    }
    let row_h = row.height();
    if row_h < 1.0 {
        return None;
    }
    let glyph = &row.glyphs[char_at - at];
    let glyph_x = origin.x + row.pos.x + glyph.pos.x;
    let right = glyph_x - clear - TAIL_GAP;
    let left = right - face;
    // The room may sit in the row's indent instead of before the glyph
    // inside it; either way it starts at the galley's edge.
    if left >= origin.x - 0.5 {
        let height = (row_h - 2.0).clamp(1.0, row_h);
        let top = origin.y + row.pos.y + (row_h - height) / 2.0;
        return Some(Rect::from_min_size(Pos2::new(left, top), Vec2::new(face, height)));
    }
    if char_at != at || idx == 0 {
        return None;
    }
    let previous = &galley.rows[idx - 1];
    if previous.ends_with_newline || previous.height() < 1.0 {
        return None;
    }
    let content_end = previous
        .glyphs
        .iter()
        .rev()
        .find(|glyph| !glyph.chr.is_whitespace())
        .map_or(origin.x + previous.pos.x, |glyph| {
            origin.x + previous.pos.x + glyph.pos.x + glyph.advance_width
        });
    let prev_h = previous.height();
    let height = (prev_h - 2.0).clamp(1.0, prev_h);
    let rect = Rect::from_min_size(
        Pos2::new(content_end + TAIL_GAP, origin.y + previous.pos.y + (prev_h - height) / 2.0),
        Vec2::new(face, height),
    );
    // The paint clip ends at the galley's widest row, not at the wrap
    // width: a pill past either would show as a stray sliver.
    let limit = origin.x + galley.job.wrap.max_width.min(galley.size().x);
    (rect.right() <= limit + 0.5).then_some(rect)
}

/// Paints every tag into the room its leading space reserved.
pub(super) fn paint_tags(
    ui: &mut egui::Ui,
    p: &Palette,
    text: &str,
    output: &egui::text_edit::TextEditOutput,
    tags: &[Tag],
    colors: &[ColorLiteral],
    editor_font: &egui::FontId,
    glyphs: &mut std::collections::HashMap<(String, u64), std::sync::Arc<egui::Galley>>,
) {
    if output.galley.job.text.as_str() != text || tags.is_empty() {
        return;
    }
    let small = pill_font(editor_font);
    // Shaped pill faces repeat every frame; reuse them per name.
    if glyphs.len() > 1024 {
        glyphs.clear();
    }
    let font_key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        small.hash(&mut hasher);
        // Two installed editor fonts can share this FontId at the
        // same size; the generation tells them apart.
        crate::ui::fonts::editor_generation(ui.ctx()).hash(&mut hasher);
        ui.ctx().pixels_per_point().to_bits().hash(&mut hasher);
        hasher.finish()
    };
    // On the frame the editor face was (re)installed, a measurement
    // can still come from the previous face: paint fresh but do
    // not retain it (the same freshness rule the galley cache uses).
    let fresh = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) != crate::ui::fonts::editor_generation_frame(ui.ctx());
    let painter = ui.painter().with_clip_rect(output.text_clip_rect);
    let radius = ui.visuals().window_corner_radius;
    let fill = p.raised.gamma_multiply(0.22);
    let starts = row_starts(&output.galley);
    let mut swatches: Vec<usize> = colors.iter().map(|literal| literal.bytes.start).collect();
    swatches.sort_unstable();
    // The rows the clip shows, plus one below it for a wrapped argument
    // whose pill stands on the last visible row.
    let (mut first_visible, mut last_visible) = (usize::MAX, 0usize);
    for (index, row) in output.galley.rows.iter().enumerate() {
        let top = output.galley_pos.y + row.pos.y;
        if top + row.height() >= output.text_clip_rect.top() && top <= output.text_clip_rect.bottom() {
            first_visible = first_visible.min(index);
            last_visible = index;
        }
    }
    if first_visible == usize::MAX {
        return;
    }
    for tag in tags {
        let Some(row) = starts.partition_point(|&start| start <= tag.char_at).checked_sub(1) else {
            continue;
        };
        if row < first_visible || row > last_visible + 1 {
            continue;
        }
        // A swatch room stands between a colour literal and its pill.
        let clear = if swatches.binary_search(&tag.at).is_ok() {
            super::syntax::COLOR_SPACE
        } else {
            0.0
        };
        let Some(rect) = pill_rect_at(&output.galley, output.galley_pos, tag.char_at, tag.face, clear, &starts) else {
            continue;
        };
        if !rect.intersects(output.text_clip_rect) {
            continue;
        }
        painter.rect_filled(rect, radius, fill);
        // PLACEHOLDER ink: the cached galley must not bake this
        // palette's muted into it, or a palette change would keep
        // painting the previous color (`paint_row_text` supplies
        // the current one).
        let glyph_key = (tag.name.to_string(), font_key);
        let glyph = match glyphs.get(&glyph_key) {
            Some(glyph) => glyph.clone(),
            None => {
                let glyph = painter.layout_no_wrap(tag.name.to_string(), small.clone(), egui::Color32::PLACEHOLDER);
                if fresh {
                    glyphs.insert(glyph_key, glyph.clone());
                }
                glyph
            }
        };
        // Centred by its ink on the pill's centre, which is the code
        // row's centre: the pill text rides the same baseline metric
        // as the code around it instead of the galley's box.
        let glyph_w = glyph.size().x;
        crate::ui::widgets::paint_row_text(&painter, glyph, rect.center().x - glyph_w / 2.0, rect.center().y, p.muted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str, lua: bool) -> Vec<(String, usize)> {
        scan_tags(source, lua)
            .into_iter()
            .map(|tag| (tag.name.to_string(), tag.at))
            .collect()
    }

    fn at(source: &str, needle: &str) -> usize {
        source.find(needle).expect("needle in source")
    }

    #[test]
    fn lsl_catalog_call_names_each_argument() {
        let source = "llSay(0, \"hi\");";
        let tags = found(source, false);
        assert_eq!(
            tags,
            vec![("Channel".to_owned(), at(source, "0, ")), ("Text".to_owned(), at(source, "\"hi\"")),]
        );
        let scanned = scan_tags(source, false);
        for tag in &scanned {
            assert_eq!(tag.char_at, source[..tag.at].chars().count());
        }
    }

    #[test]
    fn nested_call_gets_its_own_tags() {
        let source = "llSay(0, llDetectedKey(0));";
        assert_eq!(
            found(source, false),
            vec![
                ("Channel".to_owned(), at(source, "0, ")),
                ("Text".to_owned(), at(source, "llDetectedKey")),
                ("Number".to_owned(), source.rfind('(').expect("call") + 1),
            ]
        );
    }

    #[test]
    fn strings_and_comments_hide_commas_and_calls() {
        let source = "llSay(0 /* , 9 */, \"a,b\"); // llSay(1, \"no\")\nstring s = \"llSay(2, 3)\";";
        assert_eq!(
            found(source, false),
            vec![("Channel".to_owned(), at(source, "0 ")), ("Text".to_owned(), at(source, "\"a,b\"")),]
        );
    }

    #[test]
    fn angle_and_list_literals_are_one_argument() {
        let source = "llSetColor(<0.5, 1.0, 0.25>, ALL_SIDES);";
        assert_eq!(
            found(source, false),
            vec![
                ("Color".to_owned(), at(source, "<0.5")),
                ("Face".to_owned(), at(source, "ALL_SIDES")),
            ]
        );
        let own = "integer spin(vector place, rotation turn) { return 0; }\nspin(<1, 2, 3>, <0, 0, 0, 1>);";
        let call = own.rfind("spin(").expect("call");
        assert_eq!(
            found(own, false),
            vec![
                ("place".to_owned(), own[call..].find('<').expect("vector") + call),
                ("turn".to_owned(), own[call..].find(">, <").expect("rotation") + call + 3),
            ]
        );
        let list = "integer take(list values, integer n) { return n; }\ntake([1, 2, 3], 4);";
        let call = list.rfind("take(").expect("call");
        assert_eq!(
            found(list, false),
            vec![
                ("values".to_owned(), list[call..].find('[').expect("list") + call),
                ("n".to_owned(), list[call..].rfind('4').expect("second") + call),
            ]
        );
    }

    #[test]
    fn unknown_calls_and_type_only_parameters_get_nothing() {
        assert!(found("mystery(1, 2);", false).is_empty());
        assert!(found("mystery(1, 2)", true).is_empty());
        assert_eq!(
            signature_names("void demo(integer, string Named, ...)"),
            Some(vec![None, Some("Named".to_owned()), None])
        );
        assert_eq!(
            signature_names("() demo(number channel, string msg)"),
            Some(vec![Some("channel".to_owned()), Some("msg".to_owned())]),
            "a bracketed return type is not the parameter list"
        );
        let say = reference::get("ll.Say", true).expect("lua ll.Say");
        assert_eq!(
            signature_names(&say.signature),
            Some(vec![Some("channel".to_owned()), Some("msg".to_owned())])
        );
        let format = reference::get("string.format", true).expect("lua string.format");
        assert_eq!(
            signature_names(&format.signature),
            Some(vec![Some("format_string".to_owned()), None])
        );
    }

    #[test]
    fn lsl_own_functions_before_and_after_the_call() {
        let before = "integer spin(key id, float rate) { return 0; }\ndefault { state_entry() { spin(1, 0.5); } }";
        let call = before.rfind("spin(").expect("call");
        assert_eq!(
            found(before, false),
            vec![
                ("id".to_owned(), before[call..].find('1').expect("first") + call),
                ("rate".to_owned(), before[call..].find("0.5").expect("second") + call),
            ],
            "the definition's own list stays bare"
        );
        let after = "default { state_entry() { spin(1, 0.5); } }\ninteger spin(key id, float rate) { return 0; }";
        let call = after.find("spin(").expect("call");
        assert_eq!(
            found(after, false),
            vec![
                ("id".to_owned(), after[call..].find('1').expect("first") + call),
                ("rate".to_owned(), after[call..].find("0.5").expect("second") + call),
            ]
        );
        let events = "default { touch_start(integer total) { llSay(total, \"x\"); } }";
        assert_eq!(
            found(events, false),
            vec![
                ("Channel".to_owned(), at(events, "total, ")),
                ("Text".to_owned(), at(events, "\"x\"")),
            ],
            "the event handler's list stays bare"
        );
    }

    #[test]
    fn lua_catalog_and_own_functions() {
        let dotted = "ll.Say(0, \"hi\")";
        assert_eq!(
            found(dotted, true),
            vec![("channel".to_owned(), at(dotted, "0, ")), ("msg".to_owned(), at(dotted, "\"hi\"")),]
        );
        let local = "local function spin(id, rate) end\nspin(1, 0.5)";
        let call = local.rfind("spin(").expect("call");
        assert_eq!(
            found(local, true),
            vec![
                ("id".to_owned(), local[call..].find('1').expect("first") + call),
                ("rate".to_owned(), local[call..].find("0.5").expect("second") + call),
            ]
        );
        let member = "function M.run(name, count) end\nM.run(\"x\", 2)";
        let call = member.rfind("M.run(").expect("call");
        assert_eq!(
            found(member, true),
            vec![
                ("name".to_owned(), member[call..].find("\"x\"").expect("first") + call),
                ("count".to_owned(), member[call..].find(", 2").expect("second") + call + 2),
            ]
        );
        let method = "function M:run(name, count) end\nM:run(\"x\", 2)";
        let call = method.rfind("M:run(").expect("call");
        assert_eq!(
            found(method, true),
            vec![
                ("name".to_owned(), method[call..].find("\"x\"").expect("first") + call),
                ("count".to_owned(), method[call..].find(", 2").expect("second") + call + 2),
            ]
        );
    }

    #[test]
    fn lua_annotations_and_varargs_name_nothing_extra() {
        let source = "local function greet(resident: string, ...: number) end\ngreet(\"a\", 2, 3)";
        let call = source.rfind("greet(").expect("call");
        assert_eq!(
            found(source, true),
            vec![("resident".to_owned(), source[call..].find("\"a\"").expect("first") + call)]
        );
        let anon = "LLEvents:on(\"touch\", function(events) ll.Say(0, events) end)";
        assert_eq!(
            found(anon, true).iter().filter(|(name, _)| name == "events").count(),
            0,
            "an anonymous function's list stays bare: {:?}",
            found(anon, true)
        );
    }

    #[test]
    fn measured_room_is_the_word_width_plus_padding_and_gap() {
        let mut cache = TagCache::default();
        let font = egui::FontId::monospace(13.0);
        let mut measure = |name: &str| name.chars().count() as f32 * 10.0;
        let scale = 1.0f32.to_bits();
        let tags = cache
            .resolve("llSay(0, \"hi\");", false, &font, 7, scale, 10, None, &mut measure)
            .to_vec();
        assert_eq!(tags.len(), 2);
        for tag in &tags {
            let word = tag.name.chars().count() as f32 * 10.0;
            assert_eq!(tag.face, word + 2.0 * SIDE_PAD);
            assert_eq!(tag.room, room_for(word));
            assert_eq!(tag.room, word + 2.0 * SIDE_PAD + TAIL_GAP);
        }
        // Same key: no rebuild (a different measure is not consulted).
        let mut other = |_name: &str| 999.0;
        let again = cache
            .resolve("llSay(0, \"hi\");", false, &font, 7, scale, 11, Some(9), &mut other)
            .to_vec();
        assert_eq!(again, tags);
        // Fonts installed in the measured frame: remeasured next frame.
        let remeasured = cache
            .resolve("llSay(0, \"hi\");", false, &font, 7, scale, 10, Some(10), &mut other)
            .to_vec();
        assert_eq!(remeasured[0].face, face_for(999.0));
        // A display-scale change remeasures too.
        let scaled = cache
            .resolve("llSay(0, \"hi\");", false, &font, 7, 2.0f32.to_bits(), 12, Some(10), &mut measure)
            .to_vec();
        assert_eq!(scaled, tags);
        // Switching the installed editor face at the same size moves the
        // installed-at frame past the measurement: widths are redone.
        let switched = cache
            .resolve("llSay(0, \"hi\");", false, &font, 7, scale, 13, Some(13), &mut other)
            .to_vec();
        assert_eq!(switched[0].face, face_for(999.0), "a face switch at the same size remeasures");
        // An edit changes the key and moves the anchors with the text.
        let edited = "x(); llSay(0, \"hi\");";
        let moved = cache.resolve(edited, false, &font, 7, scale, 13, None, &mut measure);
        assert_eq!(moved[0].at, at(edited, "0, "));
        assert_eq!(moved[0].char_at, edited[..moved[0].at].chars().count());
    }

    #[test]
    fn adjusted_tags_shift_past_an_edit() {
        let mut cache = TagCache::default();
        let font = egui::FontId::monospace(13.0);
        let mut measure = |name: &str| name.chars().count() as f32 * 10.0;
        let scale = 1.0f32.to_bits();
        let source = "llSay(0, \"hi\"); llOther(1);";
        let tags = cache.resolve(source, false, &font, 7, scale, 10, None, &mut measure).to_vec();
        assert!(!tags.is_empty());
        // An insertion before every tag shifts all anchors by its delta.
        let inserted = format!("x{source}");
        let shifted = cache.adjusted(&inserted);
        assert_eq!(shifted.len(), tags.len());
        for (want, got) in tags.iter().zip(&shifted) {
            assert_eq!(got.at, want.at + 1);
            assert_eq!(got.char_at, want.char_at + 1);
            assert_eq!(got.name, want.name);
        }
        // An edit after the first tag's anchor leaves that tag put.
        let first_at = tags[0].at;
        let edited = format!("{}XYZ{}", &source[..first_at + 1], &source[first_at + 1..]);
        let adjusted = cache.adjusted(&edited);
        assert_eq!(adjusted[0].at, first_at);
        assert_eq!(adjusted[0].char_at, tags[0].char_at);
        // Deleting the inserted char shifts the anchors back.
        let mut cache2 = TagCache::default();
        let inserted_tags = cache2.resolve(&inserted, false, &font, 7, scale, 10, None, &mut measure).to_vec();
        let back = cache2.adjusted(source);
        assert_eq!(back.len(), inserted_tags.len());
        for (want, got) in inserted_tags.iter().zip(&back) {
            assert_eq!(got.at, want.at - 1);
            assert_eq!(got.char_at, want.char_at - 1);
        }
    }

    #[test]
    fn adjusted_does_not_slice_str_chunks_mid_character() {
        // The 32-byte chunk compares must not slice a str at a
        // boundary inside a multi-byte character (here `é` starts
        // at byte 31, so the first [0..32] chunk would split it).
        let mut cache = TagCache::default();
        let font = egui::FontId::monospace(13.0);
        let mut measure = |name: &str| name.chars().count() as f32 * 10.0;
        let scale = 1.0f32.to_bits();
        let old = format!(
            "// {}é\ndefault {{ state_entry() {{ llSay(0, \"hi\"); }} }}\n//{}",
            "a".repeat(28),
            " ".repeat(65536)
        );
        let tags = cache.resolve(&old, false, &font, 7, scale, 10, None, &mut measure).to_vec();
        assert!(!tags.is_empty());
        let edited = format!("{old}x");
        let adjusted = cache.adjusted(&edited);
        assert_eq!(adjusted.len(), tags.len());
        for (want, got) in tags.iter().zip(&adjusted) {
            assert_eq!(got.at, want.at, "an append at the end shifts nothing");
        }
    }

    #[test]
    fn reserve_room_adds_to_a_colour_swatch_gap() {
        let source = "llSetColor(<0.5, 1.0, 0.25>, ALL_SIDES);";
        let colour_at = at(source, "<0.5");
        let format = egui::TextFormat::simple(egui::FontId::monospace(13.0), egui::Color32::PLACEHOLDER);
        let mut job = LayoutJob {
            text: source.to_owned(),
            sections: vec![
                LayoutSection {
                    leading_space: 0.0,
                    byte_range: 0.into()..colour_at.into(),
                    format: format.clone(),
                },
                LayoutSection {
                    leading_space: super::super::syntax::COLOR_SPACE,
                    byte_range: colour_at.into()..source.len().into(),
                    format,
                },
            ],
            ..Default::default()
        };
        let room = room_for(20.0);
        reserve_room(&mut job, &[(colour_at, room)]);
        let marked: Vec<&LayoutSection> = job.sections.iter().filter(|section| section.leading_space != 0.0).collect();
        assert_eq!(marked.len(), 1);
        assert_eq!(marked[0].byte_range.start.0, colour_at);
        assert_eq!(
            marked[0].leading_space,
            super::super::syntax::COLOR_SPACE + room,
            "the swatch keeps its own room beside the pill's"
        );
        assert_eq!(job.text, source);
    }

    #[test]
    fn no_pill_rect_on_a_newline_and_room_follows_the_glyph() {
        let ctx = egui::Context::default();
        let source = "ab\ncd";
        let mut on_newline = None;
        let mut on_c = None;
        let mut in_room = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let job = LayoutJob::simple(
                source.to_owned(),
                egui::FontId::monospace(13.0),
                egui::Color32::PLACEHOLDER,
                f32::INFINITY,
            );
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            on_newline = pill_rect(&galley, Pos2::ZERO, 2, 20.0, 0.0);
            on_c = pill_rect(&galley, Pos2::ZERO, 3, 20.0, 0.0);
            // With room reserved before `c`, its pill stands in that room.
            let mut roomy = LayoutJob {
                text: source.to_owned(),
                sections: vec![
                    LayoutSection {
                        leading_space: 0.0,
                        byte_range: 0.into()..3.into(),
                        format: egui::TextFormat::simple(egui::FontId::monospace(13.0), egui::Color32::PLACEHOLDER),
                    },
                    LayoutSection {
                        leading_space: 30.0,
                        byte_range: 3.into()..source.len().into(),
                        format: egui::TextFormat::simple(egui::FontId::monospace(13.0), egui::Color32::PLACEHOLDER),
                    },
                ],
                ..Default::default()
            };
            reserve_room(&mut roomy, &[]);
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(roomy));
            in_room = pill_rect(&galley, Pos2::ZERO, 3, 20.0, 0.0);
        });
        output.textures_delta.clear();
        assert_eq!(on_newline, None, "the newline character has no glyph");
        assert_eq!(on_c, None, "no reserved room stands left of a row's first glyph");
        let rect = in_room.expect("room reserved before the glyph");
        assert!((rect.right() - (30.0 - TAIL_GAP)).abs() < 1.0, "{rect:?}");
        assert!(rect.center().y > 0.0, "{rect:?}");
    }

    #[test]
    fn a_wrapped_argument_pill_stands_at_the_previous_rows_end() {
        let ctx = egui::Context::default();
        let source = "aa bb cc\ndddddddddd";
        let mut wrapped = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let format = egui::TextFormat::simple(egui::FontId::monospace(13.0), egui::Color32::PLACEHOLDER);
            let job = LayoutJob {
                text: source.to_owned(),
                wrap: egui::text::TextWrapping {
                    max_width: 90.0,
                    ..Default::default()
                },
                sections: vec![
                    LayoutSection {
                        leading_space: 0.0,
                        byte_range: 0.into()..6.into(),
                        format: format.clone(),
                    },
                    LayoutSection {
                        leading_space: 30.0,
                        byte_range: 6.into()..8.into(),
                        format: format.clone(),
                    },
                    LayoutSection {
                        leading_space: 0.0,
                        byte_range: 8.into()..source.len().into(),
                        format,
                    },
                ],
                ..Default::default()
            };
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            // `cc` starts the second row: its room went with the wrap.
            wrapped = pill_rect(&galley, Pos2::ZERO, 6, 20.0, 0.0);
        });
        output.textures_delta.clear();
        let rect = wrapped.expect("the pill stands at the previous row's end");
        assert!(rect.center().y < 20.0, "on the first row, not the wrapped one: {rect:?}");
        assert!(rect.left() > 30.0, "past the first row's last word: {rect:?}");
        assert!(rect.right() <= 90.5, "inside the wrap width: {rect:?}");
    }

    #[test]
    fn lsl_comparison_after_a_value_is_no_literal_opener() {
        let source = "llSay(1 < 2, \"x\");";
        assert_eq!(
            found(source, false),
            vec![("Channel".to_owned(), at(source, "1 <")), ("Text".to_owned(), at(source, "\"x\"")),]
        );
    }

    #[test]
    fn lsl_left_shift_keeps_the_following_argument_its_own_segment() {
        let source = "llSay(1 << 2, \"x\");";
        assert_eq!(
            found(source, false),
            vec![("Channel".to_owned(), at(source, "1 <")), ("Text".to_owned(), at(source, "\"x\"")),]
        );
    }

    #[test]
    fn lua_callback_commas_stay_in_the_callback() {
        let source = "local function use(first, second) end\nuse(function() local a, b = nil, nil end, \"x\")";
        assert_eq!(
            found(source, true),
            vec![
                ("first".to_owned(), at(source, "function()")),
                ("second".to_owned(), at(source, "\"x\"")),
            ]
        );
    }

    #[test]
    fn lua_generic_declaration_names_its_call() {
        let source = "local function f<T>(value: T) return value end\nf(1)";
        assert_eq!(found(source, true), vec![("value".to_owned(), at(source, "(1)") + 1)]);
    }

    #[test]
    fn lua_local_shadowing_resolves_in_scope() {
        let source = "local function f(first) end\ndo\n    local function f(second) end\n    f(1)\nend\nf(2)";
        assert_eq!(
            found(source, true),
            vec![
                ("second".to_owned(), at(source, "(1)") + 1),
                ("first".to_owned(), at(source, "(2)") + 1),
            ]
        );
    }

    #[test]
    fn lua_call_after_concat_still_names() {
        let source = "local function label(value) end\nlocal s = \"x\" .. label(1)";
        let call = source.rfind("label(").expect("call") + "label(".len();
        assert_eq!(found(source, true), vec![("value".to_owned(), call)]);
    }

    #[test]
    fn lua_dot_call_reaches_a_colon_definition() {
        let source = "function M:run(name) end\nM.run(M, \"x\")";
        assert_eq!(found(source, true), vec![("name".to_owned(), at(source, "\"x\""))]);
    }

    #[test]
    fn lua_if_expression_closes_no_block() {
        let source = "local function use(first, second) end\nuse(function() local x = if true then 1 else 2 end, \"x\")";
        assert_eq!(
            found(source, true),
            vec![
                ("first".to_owned(), at(source, "function()")),
                ("second".to_owned(), at(source, "\"x\"")),
            ]
        );
    }

    #[test]
    fn lua_local_stays_in_its_branch() {
        let source = "local function f(outer) end\nif true then\n    local function f(inner) end\n    f(1)\nelse\n    f(2)\nend\nf(3)";
        assert_eq!(
            found(source, true),
            vec![
                ("inner".to_owned(), at(source, "(1)") + 1),
                ("outer".to_owned(), at(source, "(2)") + 1),
                ("outer".to_owned(), at(source, "(3)") + 1),
            ]
        );
    }

    #[test]
    fn lua_colon_call_drops_the_receiver_slot_of_a_dot_definition() {
        let source = "function M.run(self, value) end\nM:run(1)";
        assert_eq!(found(source, true), vec![("value".to_owned(), at(source, "(1)") + 1)]);
    }

    #[test]
    fn lua_nested_if_expression_closes_no_block() {
        let source =
            "local function use(first, second) end\nuse(function()\n    local x = if true then if false then 1 else 2 else 3\nend, \"x\")";
        assert_eq!(
            found(source, true),
            vec![
                ("first".to_owned(), at(source, "function()")),
                ("second".to_owned(), at(source, "\"x\"")),
            ]
        );
    }

    #[test]
    fn lua_expression_else_splits_no_statement_branch() {
        let source = "local function f(outer) end\nif true then\n    local function f(inner) end\n    local x = if true then 1 else 2\n    f(1)\nend\nf(2)";
        assert_eq!(
            found(source, true),
            vec![
                ("inner".to_owned(), at(source, "(1)") + 1),
                ("outer".to_owned(), at(source, "(2)") + 1),
            ]
        );
    }

    #[test]
    fn pill_font_sits_below_the_editor_font() {
        assert_eq!(pill_font(&egui::FontId::monospace(13.0)).size, 11.0);
        assert_eq!(pill_font(&egui::FontId::monospace(8.0)).size, 8.0);
    }
}
