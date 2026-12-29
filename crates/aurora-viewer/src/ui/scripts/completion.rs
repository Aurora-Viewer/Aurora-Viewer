//! Written from scratch for the script editor: the completion list under
//! the caret, snippet fills, and the pure helpers behind the reading aids.

use super::{editing, syntax::Lex};
use crate::lsl_keywords::Entry;
use std::collections::HashSet;
use std::ops::Range;

/// What a candidate is. The order is the list's kind order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Word,
    Snippet,
    Function,
    Event,
    Type,
    Constant,
    Control,
    Variable,
}

impl Kind {
    fn rank(self) -> usize {
        match self {
            Kind::Word => 0,
            Kind::Snippet => 1,
            Kind::Function => 2,
            Kind::Event => 3,
            Kind::Type => 4,
            Kind::Constant => 5,
            Kind::Control => 6,
            Kind::Variable => 7,
        }
    }

    pub(super) fn icon(self) -> &'static str {
        match self {
            Kind::Word => "typography",
            Kind::Snippet => "sparkles-filled",
            Kind::Function => "code",
            Kind::Event => "bolt-filled",
            Kind::Type => "tag-filled",
            Kind::Constant => "star-filled",
            Kind::Control => "repeat",
            Kind::Variable => "box",
        }
    }
}

/// One name the popup can insert.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Candidate {
    pub name: String,
    pub kind: Kind,
    /// Catalogue signature, or a declared name's declaration text.
    pub signature: String,
    pub help: String,
    pub declared: bool,
    pub is_function: bool,
}

impl Candidate {
    fn bare(name: String, kind: Kind) -> Self {
        Self {
            is_function: kind == Kind::Function,
            name,
            kind,
            signature: String::new(),
            help: String::new(),
            declared: false,
        }
    }
}

/// The list's state while it is shown. The token it was computed for is
/// kept so typing the same word again does not reset the selection.
pub(super) struct Popup {
    pub start: usize,
    pub before: String,
    pub items: Vec<Candidate>,
    pub selected: usize,
}

impl Popup {
    /// Move the selection, wrapping at both ends.
    pub(super) fn move_by(&mut self, down: bool) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len();
        self.selected = if down {
            (self.selected + 1) % len
        } else {
            (self.selected + len - 1) % len
        };
    }

    pub(super) fn current(&self) -> Option<&Candidate> {
        self.items.get(self.selected)
    }
}

fn is_name_char(c: char, lua: bool) -> bool {
    c.is_alphanumeric() || c == '_' || (lua && c == '.')
}

fn is_name_core(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The name ending at the end of `prefix`. A dot joins the name only
/// between core characters (member access), so a concatenation `..`
/// stops the scan instead of becoming part of the name.
fn name_before(prefix: &str, lua: bool) -> String {
    let mut picked: Vec<char> = Vec::new();
    let mut chars = prefix.chars().rev().peekable();
    let mut joined = false;
    while let Some(c) = chars.next() {
        if is_name_core(c) {
            picked.push(c);
            joined = true;
        } else if lua && c == '.' && (joined || picked.is_empty()) && chars.peek().is_some_and(|next| is_name_core(*next)) {
            picked.push(c);
            joined = false;
        } else {
            break;
        }
    }
    picked.into_iter().rev().collect()
}

/// The name starting at the start of `suffix`; `prev_core` says whether
/// the character before it is a core name character.
fn name_after(suffix: &str, lua: bool, prev_core: bool) -> String {
    let mut picked = String::new();
    let mut chars = suffix.chars().peekable();
    let mut joined = prev_core;
    while let Some(c) = chars.next() {
        if is_name_core(c) {
            picked.push(c);
            joined = true;
        } else if lua && c == '.' && joined && chars.peek().is_some_and(|next| is_name_core(*next)) {
            picked.push(c);
            joined = false;
        } else {
            break;
        }
    }
    picked
}

/// The name being typed at `caret` (char index): its start, the letters
/// before the caret, the whole word's range. Typing needs at least two
/// letters before the caret; the manual request (Ctrl+Space) passes 0.
#[cfg(test)]
pub(super) fn typed_word(source: &str, caret: usize, lua: bool) -> Option<(usize, String, Range<usize>)> {
    typed_word_min(source, caret, lua, 2, false)
}

/// As [`typed_word`] with the caller's minimum letter count. A
/// digit-leading name never qualifies, and neither does a caret in a
/// comment or a string; a directive counts only when the preprocessor
/// is enabled (`preprocessor`).
#[cfg(test)]
pub(super) fn typed_word_min(
    source: &str,
    caret: usize,
    lua: bool,
    min_letters: usize,
    preprocessor: bool,
) -> Option<(usize, String, Range<usize>)> {
    typed_word_token(
        source,
        &editing::lex_chars(source, lua),
        caret,
        lua,
        min_letters,
        preprocessor && !lua,
    )
}

fn typed_word_token(
    source: &str,
    tokens: &[(Range<usize>, Lex, Range<usize>)],
    caret: usize,
    lua: bool,
    min_letters: usize,
    allow_directive: bool,
) -> Option<(usize, String, Range<usize>)> {
    use egui::TextBuffer as _;
    let byte = source.byte_index_from_char_index(egui::text::CharIndex(caret)).0;
    let before = name_before(&source[..byte], lua);
    if before.chars().count() < min_letters {
        return None;
    }
    let start = caret - before.chars().count();
    let whole_start_byte = source.byte_index_from_char_index(egui::text::CharIndex(start)).0;
    let first = source[whole_start_byte..].chars().next();
    if first.is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    let prev_core = source[..byte].chars().last().is_some_and(is_name_core);
    let end = caret + name_after(&source[byte..], lua, prev_core).chars().count();
    if let Some(kind) = token_kind_at(tokens, caret)
        && (matches!(kind, Lex::Comment | Lex::Atom) || (kind == Lex::Directive && !allow_directive))
    {
        return None;
    }
    Some((start, before, start..end))
}

/// The kind of the token holding `caret` (char index), if any: a token
/// holds the caret when it starts before it and ends at or after it.
fn token_kind_at(tokens: &[(Range<usize>, Lex, Range<usize>)], caret: usize) -> Option<Lex> {
    let at = tokens.partition_point(|(range, _, _)| range.end < caret);
    tokens
        .get(at)
        .filter(|(range, _, _)| range.start < caret && caret <= range.end)
        .map(|(_, kind, _)| *kind)
}

/// Whether this frame's input is typing or deleting name characters, the
/// only edits that open completion on their own: paste, undo and other
/// commands change the source without it.
pub(super) fn edit_opens_completion(events: &[egui::Event], lua: bool) -> bool {
    events.iter().any(|event| match event {
        egui::Event::Text(text) => !text.is_empty() && text.chars().all(|c| is_name_char(c, lua)),
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => matches!(key, egui::Key::Backspace | egui::Key::Delete) && !modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd,
        _ => false,
    })
}

#[derive(Clone)]
struct Tok {
    chars: Range<usize>,
    bytes: Range<usize>,
    kind: Lex,
}

impl Tok {
    fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.bytes.clone()]
    }

    fn word<'a>(source: &'a str, tok: &Tok) -> &'a str {
        tok.text(source)
    }
}

fn code_tokens_from(tokens: &[(Range<usize>, Lex, Range<usize>)]) -> Vec<Tok> {
    tokens
        .iter()
        .filter(|(_, kind, _)| !matches!(kind, Lex::Space | Lex::Comment | Lex::Directive))
        .map(|(chars, kind, bytes)| Tok {
            chars: chars.clone(),
            bytes: bytes.clone(),
            kind: *kind,
        })
        .collect()
}

/// One lexed, scanned document: the token, block and declaration snapshot
/// every lookup (candidates, hover, definition, brackets) shares, built
/// once per source text instead of per call.
pub(super) struct Document {
    pub tokens: Vec<(Range<usize>, Lex, Range<usize>)>,
    code: Vec<Tok>,
    blocks: Vec<Block>,
    decls: Vec<Decl>,
}

impl Document {
    pub(super) fn build(source: &str, lua: bool, entries: &[Entry]) -> Self {
        Self::build_lexed(source, lua, entries, &super::syntax::lexed(source, lua))
    }

    /// [`Self::build`] over tokens already lexed (the shared
    /// tokenization), so the completion index does not lex again.
    pub(super) fn build_lexed(source: &str, lua: bool, entries: &[Entry], lexed: &[super::syntax::Lexed]) -> Self {
        let tokens = editing::lex_chars_from(lexed, source);
        let code = code_tokens_from(&tokens);
        let (blocks, decls) = if lua {
            scan_slua(source, &code)
        } else {
            scan_lsl(source, &code, entries)
        };
        Self {
            tokens,
            code,
            blocks,
            decls,
        }
    }

    pub(super) fn typed_word_min(
        &self,
        source: &str,
        caret: usize,
        lua: bool,
        min_letters: usize,
        preprocessor: bool,
    ) -> Option<(usize, String, Range<usize>)> {
        typed_word_token(source, &self.tokens, caret, lua, min_letters, preprocessor && !lua)
    }

    pub(super) fn word_at(&self, source: &str, caret: usize, lua: bool) -> Option<(Range<usize>, String)> {
        word_at_tokens(source, &self.tokens, caret, lua)
    }

    pub(super) fn declaration_at(&self, source: &str, caret: usize, lua: bool) -> Option<Declaration> {
        let (range, word) = word_at_tokens(source, &self.tokens, caret, lua)?;
        let here = caret_block(&self.blocks, &self.code, caret);
        let mut best: Option<(usize, usize, &Decl)> = None;
        for decl in &self.decls {
            if decl.name != word {
                continue;
            }
            let name_start = decl.from;
            if name_start <= caret && caret <= decl.at {
                return Some(to_declaration(decl, lua));
            }
            if !decl.holds(range.start, here, &self.blocks) {
                continue;
            }
            // depth of the declaration's block below the caret's block;
            // at the same depth the latest preceding declaration wins, so
            // a same-block shadowing local takes over at its declaration
            let depth = decl_depth(&self.blocks, decl.block, here);
            if best.is_none_or(|(bp, ba, _)| depth < bp || (depth == bp && decl.at > ba)) {
                best = Some((depth, decl.at, decl));
            }
        }
        best.map(|(_, _, decl)| to_declaration(decl, lua))
    }
}

fn prefix_ci(name: &str, before: &str) -> bool {
    name.to_lowercase().starts_with(&before.to_lowercase())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Root,
    State,
    Body,
}

struct Block {
    open: usize,
    close: usize,
    parent: Option<usize>,
    kind: BlockKind,
    params: Vec<Decl>,
}

#[derive(Clone)]
struct Decl {
    name: String,
    kind: Kind,
    detail: String,
    is_function: bool,
    is_param: bool,
    global: bool,
    /// Char index just past the declared name.
    at: usize,
    /// Char index where the declared name starts (before `at` by
    /// the name's own length, except a dotted Lua name written
    /// with spaces, whose written span is longer than its name).
    from: usize,
    block: usize,
}

impl Decl {
    fn holds(&self, caret: usize, caret_block: usize, blocks: &[Block]) -> bool {
        if self.global {
            return true;
        }
        if self.at > caret {
            return false;
        }
        let mut block = Some(caret_block);
        while let Some(id) = block {
            if id == self.block {
                return true;
            }
            block = blocks.get(id).and_then(|b| b.parent);
        }
        false
    }
}

/// Steps from `here` up to `decl_block` (0 when it is `here` itself,
/// `usize::MAX` when it is not an ancestor): how deep a declaration
/// sits below the caret, shared by lookup and candidate choice.
fn decl_depth(blocks: &[Block], decl_block: usize, here: usize) -> usize {
    let mut block = Some(here);
    let mut steps = 0;
    while let Some(id) = block {
        if id == decl_block {
            return steps;
        }
        block = blocks.get(id).and_then(|b| b.parent);
        steps += 1;
    }
    usize::MAX
}

/// The innermost block whose char span holds `caret`.
fn caret_block(blocks: &[Block], code: &[Tok], caret: usize) -> usize {
    let mut best = 0;
    let mut best_span = usize::MAX;
    for (id, block) in blocks.iter().enumerate() {
        let open = if block.open == usize::MAX {
            0
        } else {
            code.get(block.open).map_or(0, |tok| tok.chars.start)
        };
        let close = if block.close == usize::MAX {
            usize::MAX
        } else {
            code.get(block.close).map_or(usize::MAX, |tok| tok.chars.end)
        };
        if open < caret && caret <= close {
            let span = close.saturating_sub(open);
            if span < best_span {
                best_span = span;
                best = id;
            }
        }
    }
    best
}

/// The parcel of a header's parameters: type-led segments for LSL when
/// `typed`, plain names for SLua.
fn parse_params(source: &str, code: &[Tok], from: usize, to: usize, typed: bool) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut segment: Vec<&Tok> = Vec::new();
    let mut depth = 0i32;
    let finish = |seg: &[&Tok], out: &mut Vec<Decl>| {
        let words: Vec<&&Tok> = seg.iter().filter(|t| t.kind == Lex::Word).collect();
        if typed {
            if words.len() >= 2 && Tok::word(source, words[0]) != "void" {
                let ty = Tok::word(source, words[0]);
                let name = Tok::word(source, words[1]);
                out.push(Decl {
                    name: name.to_owned(),
                    kind: Kind::Variable,
                    is_param: true,
                    detail: format!("{ty} {name}"),
                    is_function: false,
                    global: false,
                    at: words[1].chars.end,
                    from: words[1].chars.start,
                    block: usize::MAX,
                });
            }
        } else if let Some(first) = words.first() {
            out.push(Decl {
                name: Tok::word(source, first).to_owned(),
                kind: Kind::Variable,
                is_param: true,
                detail: String::new(),
                is_function: false,
                global: false,
                at: first.chars.end,
                from: first.chars.start,
                block: usize::MAX,
            });
        }
    };
    for tok in code.iter().skip(from).take(to.saturating_sub(from)) {
        match tok.text(source) {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            "," if depth == 0 => {
                finish(&segment, &mut out);
                segment.clear();
                continue;
            }
            _ => {}
        }
        segment.push(tok);
    }
    finish(&segment, &mut out);
    out
}

const BASIC_TYPES: &[&str] = &[
    "integer",
    "float",
    "string",
    "vector",
    "rotation",
    "quaternion",
    "key",
    "list",
    "void",
];

fn type_words(entries: &[Entry]) -> HashSet<String> {
    let mut types: HashSet<String> = BASIC_TYPES.iter().map(|s| s.to_string()).collect();
    for entry in entries {
        if entry.group == "types" {
            types.insert(entry.name.clone());
        }
    }
    types
}

/// LSL declarations and brace blocks. Returns (blocks, declarations).
fn scan_lsl(source: &str, code: &[Tok], entries: &[Entry]) -> (Vec<Block>, Vec<Decl>) {
    let types = type_words(entries);
    let mut blocks: Vec<Block> = vec![Block {
        open: usize::MAX,
        close: usize::MAX,
        parent: None,
        kind: BlockKind::Root,
        params: Vec::new(),
    }];
    let mut decls: Vec<Decl> = Vec::new();
    let mut stack: Vec<usize> = vec![0];
    for i in 0..code.len() {
        let tok = &code[i];
        match tok.text(source) {
            "{" => {
                let parent = *stack.last().expect("root block");
                let mut kind = BlockKind::Body;
                let mut params: Vec<Decl> = Vec::new();
                if i > 0 && code[i - 1].text(source) == ")" {
                    // the matching '(' and the word before it
                    let mut depth = 0i32;
                    let mut open = None;
                    for j in (0..i).rev() {
                        match code[j].text(source) {
                            ")" => depth += 1,
                            "(" => {
                                depth -= 1;
                                if depth == 0 {
                                    open = Some(j);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(open_at) = open.filter(|o| *o > 0) {
                        let before = &code[open_at - 1];
                        let head = Tok::word(source, before);
                        if matches!(head, "if" | "for" | "while" | "switch" | "else" | "do" | "state") {
                            // a condition header declares no parameters
                        } else if parent == 0 {
                            let type_before = open_at >= 2 && {
                                let t = Tok::word(source, &code[open_at - 2]);
                                types.contains(t)
                            };
                            // a header with no return type, at a file-scope
                            // statement boundary: a user function too. (At
                            // state scope the branch below keeps event names
                            // out of the declared names.)
                            let bare = before.kind == Lex::Word && (open_at < 2 || matches!(code[open_at - 2].text(source), ";" | "}"));
                            if type_before && before.kind == Lex::Word {
                                params = parse_params(source, code, open_at + 1, i - 1, true);
                                let ret = Tok::word(source, &code[open_at - 2]);
                                let list: Vec<&str> = params.iter().map(|p| p.detail.as_str()).collect();
                                decls.push(Decl {
                                    name: head.to_owned(),
                                    kind: Kind::Function,
                                    is_param: false,
                                    detail: format!("{ret} {head}({})", list.join(", ")),
                                    is_function: true,
                                    global: true,
                                    at: before.chars.end,
                                    from: before.chars.start,
                                    block: 0,
                                });
                            } else if bare {
                                params = parse_params(source, code, open_at + 1, i - 1, true);
                                let list: Vec<&str> = params.iter().map(|p| p.detail.as_str()).collect();
                                decls.push(Decl {
                                    name: head.to_owned(),
                                    kind: Kind::Function,
                                    is_param: false,
                                    detail: format!("{head}({})", list.join(", ")),
                                    is_function: true,
                                    global: true,
                                    at: before.chars.end,
                                    from: before.chars.start,
                                    block: 0,
                                });
                            }
                        } else if blocks[parent].kind == BlockKind::State && before.kind == Lex::Word {
                            // an event header inside a state: its name is
                            // not a declared name, its parameters are
                            params = parse_params(source, code, open_at + 1, i - 1, true);
                        }
                    }
                } else if i > 0 && code[i - 1].kind == Lex::Word && parent == 0 {
                    let two_back = i >= 2 && Tok::word(source, &code[i - 2]) == "state";
                    if Tok::word(source, &code[i - 1]) == "default" || two_back {
                        kind = BlockKind::State;
                    }
                }
                let id = blocks.len();
                for param in &mut params {
                    param.block = id;
                }
                blocks.push(Block {
                    open: i,
                    close: usize::MAX,
                    parent: Some(parent),
                    kind,
                    params,
                });
                stack.push(id);
            }
            "}" if stack.len() > 1 => {
                let id = stack.pop().expect("stack checked");
                blocks[id].close = i;
            }
            _ => {}
        }
    }
    for block in &blocks {
        decls.extend(block.params.iter().cloned());
    }
    // locals and globals: type-led words at a statement start
    let open_block: std::collections::HashMap<usize, usize> = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.open != usize::MAX)
        .map(|(id, b)| (b.open, id))
        .collect();
    let mut scope: Vec<usize> = vec![0];
    let mut parens: Vec<String> = Vec::new();
    let mut i = 0;
    while i < code.len() {
        let tok = &code[i];
        match tok.text(source) {
            "{" => {
                if let Some(id) = open_block.get(&i) {
                    scope.push(*id);
                }
            }
            "}" => {
                if scope.len() > 1 {
                    scope.pop();
                }
            }
            "(" => parens.push(if i > 0 && code[i - 1].kind == Lex::Word {
                Tok::word(source, &code[i - 1]).to_owned()
            } else {
                String::new()
            }),
            ")" => {
                parens.pop();
            }
            _ => {}
        }
        if tok.kind == Lex::Word {
            let ty = Tok::word(source, tok);
            // a statement start, or the initialiser of a for header; the
            // parameters of a declaration header are not locals
            let statement_start = i == 0
                || match code[i - 1].text(source) {
                    ";" | "{" | "}" => parens.is_empty(),
                    "(" => parens.last().is_some_and(|head| head == "for"),
                    _ => false,
                };
            if statement_start
                && ty != "void"
                && types.contains(ty)
                && code.get(i + 1).is_some_and(|t| t.kind == Lex::Word)
                && code.get(i + 2).is_none_or(|t| t.text(source) != "(")
            {
                let ty = ty.to_owned();
                // A for-initialiser's scope is the loop body, not the
                // enclosing block the header sits in: find the body's
                // block (the `{` after the header's closing paren) when
                // the body is braced, else keep the enclosing block.
                let mut decl_block = *scope.last().unwrap_or(&0);
                if i > 0 && code[i - 1].text(source) == "(" && parens.last().is_some_and(|head| head == "for") {
                    let mut depth = 1i32;
                    let mut j = i;
                    while j < code.len() && depth > 0 {
                        match code[j].text(source) {
                            "(" => depth += 1,
                            ")" => depth -= 1,
                            _ => {}
                        }
                        if depth > 0 {
                            j += 1;
                        }
                    }
                    if depth == 0
                        && code.get(j + 1).is_some_and(|t| t.text(source) == "{")
                        && let Some(id) = open_block.get(&(j + 1))
                    {
                        decl_block = *id;
                    }
                }
                let mut at = i + 1;
                loop {
                    let name_tok = &code[at];
                    let name = Tok::word(source, name_tok);
                    decls.push(Decl {
                        name: name.to_owned(),
                        kind: Kind::Variable,
                        is_param: false,
                        detail: format!("{ty} {name}"),
                        is_function: false,
                        global: decl_block == 0,
                        at: name_tok.chars.end,
                        from: name_tok.chars.start,
                        block: decl_block,
                    });
                    // further declarators of the same statement
                    let mut depth = 0i32;
                    let mut j = at + 1;
                    let mut more = None;
                    while j < code.len() {
                        match code[j].text(source) {
                            "(" | "[" | "{" => depth += 1,
                            ")" | "]" | "}" => {
                                if depth == 0 {
                                    break;
                                }
                                depth -= 1;
                            }
                            "," if depth == 0 => {
                                more = code.get(j + 1).filter(|t| t.kind == Lex::Word).map(|_| j + 1);
                                break;
                            }
                            ";" if depth == 0 => break,
                            _ => {}
                        }
                        j += 1;
                    }
                    match more {
                        Some(next) => at = next,
                        None => break,
                    }
                }
            }
        }
        i += 1;
    }
    (blocks, decls)
}

/// SLua declarations and keyword blocks. Returns (blocks, declarations);
/// block spans are token indexes, `open` is the keyword's token.
fn scan_slua(source: &str, code: &[Tok]) -> (Vec<Block>, Vec<Decl>) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Span {
        Function,
        Plain,
        If,
        ExprIf,
        ForWhile,
        Repeat,
    }
    struct Open {
        kind: Span,
        /// The scope block this span contributes, if any: an if tracks
        /// its current branch block, an if-expression none.
        block: Option<usize>,
        saw_do: bool,
        saw_else: bool,
        /// Token index just past a repeat block's `until` condition:
        /// body locals stay in scope through that condition.
        close_at: Option<usize>,
    }
    let enclosing = |stack: &[Open]| stack.iter().rev().find_map(|o| o.block).unwrap_or(0);
    let mut blocks: Vec<Block> = vec![Block {
        open: usize::MAX,
        close: usize::MAX,
        parent: None,
        kind: BlockKind::Root,
        params: Vec::new(),
    }];
    let mut decls: Vec<Decl> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let push_block = |blocks: &mut Vec<Block>, parent: usize, open: usize, params: Vec<Decl>| -> usize {
        let id = blocks.len();
        blocks.push(Block {
            open,
            close: usize::MAX,
            parent: Some(parent),
            kind: BlockKind::Body,
            params,
        });
        id
    };
    let mut i = 0;
    while i < code.len() {
        while let Some(pos) = stack.iter().position(|o| o.close_at == Some(i)) {
            let opened = stack[pos].block;
            stack.remove(pos);
            if let Some(id) = opened {
                blocks[id].close = i - 1;
            }
        }
        let tok = &code[i];
        if tok.kind != Lex::Word {
            i += 1;
            continue;
        }
        let word = Tok::word(source, tok);
        let current = enclosing(&stack);
        match word {
            "function" => {
                let local_kw = i > 0 && Tok::word(source, &code[i - 1]) == "local";
                // optional dotted name, then the parameter list
                let mut j = i + 1;
                let mut name: Option<(String, usize, usize)> = None;
                if code.get(j).is_some_and(|t| t.kind == Lex::Word) {
                    let name_from = code[j].chars.start;
                    let mut text = Tok::word(source, &code[j]).to_owned();
                    let mut end = code[j].chars.end;
                    while code.get(j + 1).is_some_and(|t| t.text(source) == ".") && code.get(j + 2).is_some_and(|t| t.kind == Lex::Word) {
                        text.push('.');
                        text.push_str(Tok::word(source, &code[j + 2]));
                        end = code[j + 2].chars.end;
                        j += 2;
                    }
                    if code.get(j + 1).is_some_and(|t| t.text(source) == "(") {
                        name = Some((text, end, name_from));
                        j += 1;
                    }
                }
                let mut params: Vec<Decl> = Vec::new();
                if code.get(j).is_some_and(|t| t.text(source) == "(") {
                    let mut depth = 0i32;
                    let mut close = j;
                    for (off, tok) in code.iter().skip(j).enumerate() {
                        match tok.text(source) {
                            "(" => depth += 1,
                            ")" => {
                                depth -= 1;
                                if depth == 0 {
                                    close = j + off;
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    params = parse_params(source, code, j + 1, close, false);
                    j = close;
                }
                if let Some((name, at, from)) = name {
                    let list: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
                    let (block, global, detail) = if local_kw {
                        (current, false, format!("local function {name}({})", list.join(", ")))
                    } else if current == 0 {
                        (0, true, format!("function {name}({})", list.join(", ")))
                    } else {
                        (current, false, format!("function {name}({})", list.join(", ")))
                    };
                    decls.push(Decl {
                        name,
                        kind: Kind::Function,
                        is_param: false,
                        detail,
                        is_function: true,
                        global,
                        at,
                        from,
                        block,
                    });
                }
                let id = push_block(&mut blocks, current, i, Vec::new());
                for param in &mut params {
                    param.block = id;
                }
                blocks[id].params = params;
                stack.push(Open {
                    kind: Span::Function,
                    block: Some(id),
                    saw_do: false,
                    saw_else: false,
                    close_at: None,
                });
                i = j + 1;
                continue;
            }
            "if" => {
                let prev = if i > 0 {
                    let prev = &code[i - 1];
                    Some((prev.kind, prev.text(source)))
                } else {
                    None
                };
                let enclosing_expr = stack.last().is_some_and(|o| o.kind == Span::ExprIf);
                if editing::lua_if_is_statement(prev, enclosing_expr) {
                    let id = push_block(&mut blocks, current, i, Vec::new());
                    stack.push(Open {
                        kind: Span::If,
                        block: Some(id),
                        saw_do: false,
                        saw_else: false,
                        close_at: None,
                    });
                } else {
                    // an if-expression: no scope, and no `end` of its own
                    stack.push(Open {
                        kind: Span::ExprIf,
                        block: None,
                        saw_do: false,
                        saw_else: false,
                        close_at: None,
                    });
                }
            }
            "for" | "while" => {
                // a `for` declares its loop variables for the loop's scope
                let mut params: Vec<Decl> = Vec::new();
                if word == "for" {
                    let mut j = i + 1;
                    while let Some(tok) = code.get(j) {
                        if tok.kind != Lex::Word && tok.text(source) != "," {
                            break;
                        }
                        if tok.kind == Lex::Word {
                            let name = Tok::word(source, tok);
                            if name == "in" {
                                break;
                            }
                            params.push(Decl {
                                name: name.to_owned(),
                                kind: Kind::Variable,
                                is_param: true,
                                detail: String::new(),
                                is_function: false,
                                global: false,
                                at: tok.chars.end,
                                from: tok.chars.start,
                                block: usize::MAX,
                            });
                        }
                        j += 1;
                    }
                }
                let id = push_block(&mut blocks, current, i, Vec::new());
                for param in &mut params {
                    param.block = id;
                }
                blocks[id].params = params;
                stack.push(Open {
                    kind: Span::ForWhile,
                    block: Some(id),
                    saw_do: false,
                    saw_else: false,
                    close_at: None,
                });
            }
            "do" => {
                if stack.last().is_some_and(|o| o.kind == Span::ForWhile && !o.saw_do) {
                    // the loop's own `do`: the same scope, not a new one
                    stack.last_mut().expect("loop open").saw_do = true;
                } else {
                    let id = push_block(&mut blocks, current, i, Vec::new());
                    stack.push(Open {
                        kind: Span::Plain,
                        block: Some(id),
                        saw_do: false,
                        saw_else: false,
                        close_at: None,
                    });
                }
            }
            "repeat" => {
                let id = push_block(&mut blocks, current, i, Vec::new());
                stack.push(Open {
                    kind: Span::Repeat,
                    block: Some(id),
                    saw_do: false,
                    saw_else: false,
                    close_at: None,
                });
            }
            "else" | "elseif" => {
                // an `else` after an expression's own `else` belongs to
                // the conditional outside it; drop spent expressions first
                while stack.last().is_some_and(|o| o.kind == Span::ExprIf && o.saw_else) {
                    stack.pop();
                }
                match stack.last_mut() {
                    Some(top) if top.kind == Span::ExprIf => {
                        if word == "else" {
                            top.saw_else = true;
                        }
                    }
                    Some(top) if top.kind == Span::If => {
                        // a sibling branch: the old branch's locals end
                        // here, the new branch scopes under the parent
                        let old = top.block.expect("if branch");
                        blocks[old].close = i;
                        let parent = blocks[old].parent.unwrap_or(0);
                        let id = push_block(&mut blocks, parent, i, Vec::new());
                        top.block = Some(id);
                    }
                    _ => {}
                }
            }
            "end" => {
                if let Some(pos) = stack.iter().rposition(|o| o.kind != Span::Repeat && o.kind != Span::ExprIf) {
                    let opened = stack[pos].block;
                    stack.truncate(pos);
                    if let Some(id) = opened {
                        blocks[id].close = i;
                    }
                }
            }
            "until" => {
                if let Some(pos) = stack.iter().rposition(|o| o.kind == Span::Repeat) {
                    // Body locals hold through the condition: the block
                    // closes at the condition expression's last token.
                    // The scan stops at `;`, at a bracket closing an
                    // outer span, or at a word/atom juxtaposed after a
                    // value-ending token (the next statement), at bracket
                    // depth zero — newlines do not end it, so a condition
                    // wrapped over lines still counts.
                    let mut close = i;
                    let mut depth = 0i32;
                    while let Some(next) = code.get(close + 1) {
                        let text = next.text(source);
                        if text == ";" || (depth == 0 && matches!(text, ")" | "]" | "}")) {
                            break;
                        }
                        if depth == 0 && close > i {
                            let prev = &code[close];
                            let prev_ends_value = match prev.kind {
                                Lex::Atom => true,
                                Lex::Word => !matches!(Tok::word(source, prev), "and" | "or" | "not"),
                                Lex::Punct => matches!(prev.text(source), ")" | "]" | "}"),
                                _ => false,
                            };
                            let juxtaposed = matches!(next.kind, Lex::Atom) || (next.kind == Lex::Word && !matches!(text, "and" | "or"));
                            if prev_ends_value && juxtaposed {
                                break;
                            }
                        }
                        match text {
                            "(" | "[" | "{" => depth += 1,
                            ")" | "]" | "}" => depth -= 1,
                            _ => {}
                        }
                        close += 1;
                    }
                    stack[pos].close_at = Some(close + 1);
                }
            }
            "local"
                if code
                    .get(i + 1)
                    .is_some_and(|t| t.kind == Lex::Word && Tok::word(source, t) != "function") =>
            {
                let mut j = i + 1;
                loop {
                    let name_tok = &code[j];
                    let name = Tok::word(source, name_tok);
                    decls.push(Decl {
                        name: name.to_owned(),
                        kind: Kind::Variable,
                        is_param: false,
                        detail: if current == 0 { String::new() } else { format!("local {name}") },
                        is_function: false,
                        global: false,
                        at: name_tok.chars.end,
                        from: name_tok.chars.start,
                        block: current,
                    });
                    if code.get(j + 1).is_some_and(|t| t.text(source) == ",") && code.get(j + 2).is_some_and(|t| t.kind == Lex::Word) {
                        j += 2;
                    } else {
                        break;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    for block in &blocks {
        decls.extend(block.params.iter().cloned());
    }
    (blocks, decls)
}

fn kind_of(entry: &Entry) -> Kind {
    match entry.group.as_str() {
        "functions" => Kind::Function,
        "events" => Kind::Event,
        "types" => Kind::Type,
        "constants" => Kind::Constant,
        _ => Kind::Control,
    }
}

/// Candidates for the word being typed at `caret`, strongest first.
/// Candidates for typing: at least two letters before the caret.
#[cfg(test)]
pub(super) fn candidates(source: &str, caret: usize, lua: bool, entries: &[Entry]) -> Vec<Candidate> {
    candidates_min(source, caret, lua, entries, 2, false, false)
}

/// Candidates with the caller's minimum letter count (0 for Ctrl+Space).
#[cfg(test)]
pub(super) fn candidates_min(
    source: &str,
    caret: usize,
    lua: bool,
    entries: &[Entry],
    min_letters: usize,
    preprocessor: bool,
    switches: bool,
) -> Vec<Candidate> {
    Document::build(source, lua, entries).candidates_min(source, caret, lua, entries, min_letters, preprocessor, switches)
}

/// The preprocessor directives, with a short form of each one's argument.
const DIRECTIVES: &[(&str, &str)] = &[
    ("include", "#include \"file\""),
    ("define", "#define NAME value"),
    ("undef", "#undef NAME"),
    ("if", "#if condition"),
    ("ifdef", "#ifdef NAME"),
    ("ifndef", "#ifndef NAME"),
    ("elif", "#elif condition"),
    ("else", "#else"),
    ("endif", "#endif"),
    ("pragma", "#pragma once"),
    ("line", "#line number \"file\""),
    ("error", "#error message"),
    ("warning", "#warning message"),
];

/// Names defined by this source's own `#define` directives.
fn defined_macros(source: &str, tokens: &[(Range<usize>, Lex, Range<usize>)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (_, kind, bytes) in tokens {
        if *kind != Lex::Directive {
            continue;
        }
        let Some(rest) = source[bytes.clone()].trim_start().strip_prefix('#') else {
            continue;
        };
        let mut words = rest.split_whitespace();
        if words.next() != Some("define") {
            continue;
        }
        let Some(arg) = words.next() else { continue };
        let name: String = arg.chars().take_while(|c| is_name_core(*c)).collect();
        if !name.is_empty() && !name.chars().next().is_some_and(|c| c.is_ascii_digit()) && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

impl Document {
    pub(super) fn candidates_min(
        &self,
        source: &str,
        caret: usize,
        lua: bool,
        entries: &[Entry],
        min_letters: usize,
        preprocessor: bool,
        switches: bool,
    ) -> Vec<Candidate> {
        let blocks = &self.blocks;
        let decls = &self.decls;
        let code = &self.code;
        let Some((start, before, whole)) = self.typed_word_min(source, caret, lua, min_letters, preprocessor) else {
            return Vec::new();
        };
        if token_kind_at(&self.tokens, caret) == Some(Lex::Directive) {
            // Only reachable with the preprocessor enabled: inside a
            // directive line the candidates are the directive names.
            let mut out: Vec<Candidate> = DIRECTIVES
                .iter()
                .filter(|(name, _)| prefix_ci(name, &before))
                .map(|(name, signature)| Candidate {
                    name: name.to_string(),
                    kind: Kind::Control,
                    signature: signature.to_string(),
                    help: String::new(),
                    declared: false,
                    is_function: false,
                })
                .collect();
            out.sort_by(|a, b| (a.name != before).cmp(&(b.name != before)).then_with(|| a.name.cmp(&b.name)));
            return out;
        }
        let here = caret_block(blocks, code, caret);
        let macros: Vec<String> = if preprocessor && !lua {
            defined_macros(source, &self.tokens)
        } else {
            Vec::new()
        };
        let mut catalogue: HashSet<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        if !lua {
            catalogue.extend(["default", "switch", "case", "break"]);
        }
        catalogue.extend(macros.iter().map(|name| name.as_str()));
        let declared_anywhere: HashSet<&str> = decls.iter().map(|d| d.name.as_str()).collect();
        let typed_whole = &source[source.char_indices().nth(whole.start).map_or(0, |(b, _)| b)
            ..source.char_indices().nth(whole.end).map_or(source.len(), |(b, _)| b)];

        let mut out: Vec<Candidate> = Vec::new();
        // One declaration per name before display order applies: the
        // innermost visible one (latest preceding at the same depth),
        // the same choice `declaration_at` makes, so a shadowing local
        // is not hidden behind the function it shadows.
        let mut visible: Vec<&Decl> = Vec::new();
        for decl in decls {
            if !decl.holds(caret, here, blocks) || !prefix_ci(&decl.name, &before) {
                continue;
            }
            let depth = decl_depth(blocks, decl.block, here);
            match visible.iter_mut().find(|slot| slot.name == decl.name) {
                Some(slot) => {
                    let slot_depth = decl_depth(blocks, slot.block, here);
                    if depth < slot_depth || (depth == slot_depth && decl.at > slot.at) {
                        *slot = decl;
                    }
                }
                None => visible.push(decl),
            }
        }
        for decl in visible {
            out.push(Candidate {
                name: decl.name.clone(),
                kind: decl.kind,
                signature: decl.detail.clone(),
                help: String::new(),
                declared: true,
                is_function: decl.is_function,
            });
        }
        for entry in entries {
            if prefix_ci(&entry.name, &before) {
                let kind = kind_of(entry);
                out.push(Candidate {
                    name: entry.name.clone(),
                    kind,
                    signature: entry.signature.clone(),
                    help: entry.tooltip.clone(),
                    declared: false,
                    is_function: kind == Kind::Function,
                });
            }
        }
        for name in snippet_names(lua) {
            if prefix_ci(name, &before) {
                out.push(Candidate::bare(name.to_string(), Kind::Snippet));
            }
        }
        if preprocessor && !lua {
            for name in &macros {
                if prefix_ci(name, &before) {
                    out.push(Candidate {
                        name: name.clone(),
                        kind: Kind::Constant,
                        signature: format!("#define {name}"),
                        help: String::new(),
                        declared: true,
                        is_function: false,
                    });
                }
            }
            if switches && prefix_ci("switch", &before) {
                out.push(Candidate {
                    name: "switch".to_owned(),
                    kind: Kind::Function,
                    signature: "switch (value) { case ... }".to_owned(),
                    help: String::new(),
                    declared: false,
                    is_function: true,
                });
            }
        }
        let mut seen_words: HashSet<&str> = HashSet::new();
        for tok in code {
            if tok.kind != Lex::Word {
                continue;
            }
            let text = Tok::word(source, tok);
            if text.chars().count() < 2
                || text == typed_whole
                || catalogue.contains(text)
                || declared_anywhere.contains(text)
                || !prefix_ci(text, &before)
                || !seen_words.insert(text)
            {
                continue;
            }
            out.push(Candidate::bare(text.to_owned(), Kind::Word));
        }

        out.sort_by(|a, b| {
            let tier = |c: &Candidate| {
                if c.name == before {
                    0
                } else if c.name.starts_with(&before) {
                    1
                } else {
                    2
                }
            };
            tier(a)
                .cmp(&tier(b))
                .then_with(|| b.declared.cmp(&a.declared))
                .then_with(|| a.kind.rank().cmp(&b.kind.rank()))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut seen: HashSet<String> = HashSet::new();
        out.retain(|c| seen.insert(c.name.clone()));
        out.truncate(64);
        let _ = start;
        out
    }
}

/// A name declared in the script itself, as hover and go-to-definition
/// show and jump to it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Declaration {
    pub name: String,
    /// Its declaration text: "integer total", "string greet(key who)".
    pub signature: String,
    /// Char range of the declared name.
    pub range: Range<usize>,
}

/// The word at `caret` (char index) and its range, unless the caret is in
/// a comment, a string or a directive.
fn word_at_tokens(source: &str, tokens: &[(Range<usize>, Lex, Range<usize>)], caret: usize, lua: bool) -> Option<(Range<usize>, String)> {
    use egui::TextBuffer as _;
    let byte = source.byte_index_from_char_index(egui::text::CharIndex(caret)).0;
    let before = name_before(&source[..byte], lua).chars().count();
    let prev_core = source[..byte].chars().last().is_some_and(is_name_core);
    let after = name_after(&source[byte..], lua, prev_core).chars().count();
    if before + after == 0 {
        return None;
    }
    if let Some(kind) = token_kind_at(tokens, caret)
        && matches!(kind, Lex::Comment | Lex::Directive | Lex::Atom)
    {
        return None;
    }
    let start = caret - before;
    let end = caret + after;
    let start_byte = source.byte_index_from_char_index(egui::text::CharIndex(start)).0;
    let end_byte = source.byte_index_from_char_index(egui::text::CharIndex(end)).0;
    Some((start..end, source[start_byte..end_byte].to_owned()))
}

/// The declaration holding at `caret` for the word there, if any: the
/// innermost one in scope (the declaration's own name always counts).
pub(super) fn declaration_at(source: &str, caret: usize, lua: bool, entries: &[Entry]) -> Option<Declaration> {
    Document::build(source, lua, entries).declaration_at(source, caret, lua)
}

fn to_declaration(decl: &Decl, lua: bool) -> Declaration {
    let signature = if lua && decl.kind == Kind::Variable {
        if decl.is_param {
            decl.name.clone()
        } else if decl.detail.is_empty() {
            format!("local {}", decl.name)
        } else {
            decl.detail.clone()
        }
    } else {
        decl.detail.clone()
    };
    Declaration {
        name: decl.name.clone(),
        signature,
        range: decl.from..decl.at,
    }
}

/// The text inserted for a chosen candidate that is no snippet: its name,
/// plus a call opener for a function whose next character is not one.
pub(super) fn accepted_text(candidate: &Candidate, next: Option<char>) -> String {
    let mut text = candidate.name.clone();
    if candidate.is_function && next != Some('(') {
        text.push('(');
    }
    text
}

/// Height of the popup's signature-and-help band for a candidate: room
/// only for what there is to show, and none at all for a bare name.
pub(super) fn band_height(candidate: &Candidate) -> f32 {
    let has_signature = !candidate.signature.is_empty();
    let has_help = !help_preview(&candidate.help).is_empty();
    match (has_signature, has_help) {
        (false, false) => 0.0,
        (true, false) => 22.0,
        (false, true) => 40.0,
        (true, true) => 58.0,
    }
}

/// The help shown under a candidate: its first two non-empty lines joined
/// into one paragraph, with an ellipsis when more was cut.
pub(super) fn help_preview(help: &str) -> String {
    let lines: Vec<&str> = help.lines().filter(|line| !line.trim().is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines[..lines.len().min(2)].join(" ");
    if lines.len() > 2 {
        out.push('…');
    }
    out
}

// --- snippets ---

/// A snippet body with its placeholders as char ranges in the body.
pub(super) struct SnippetText {
    pub body: String,
    /// (placeholder number, char range) in appearance order.
    pub stops: Vec<(usize, Range<usize>)>,
}

fn snippet_template(name: &str, lua: bool) -> Option<&'static str> {
    // ⟨n⟩ and ⟨n:default⟩ mark the numbered placeholders
    Some(match (name, lua) {
        ("if", false) => "if (⟨1:condition⟩)\n{\n⟨2⟩\n}",
        ("for", false) => "for (integer i = 0; i < ⟨1:count⟩; ++i)\n{\n⟨2⟩\n}",
        ("while", false) => "while (⟨1:condition⟩)\n{\n⟨2⟩\n}",
        ("do", false) => "do\n{\n⟨1⟩\n} while (⟨2:condition⟩);",
        ("state", false) => "state ⟨1:name⟩\n{\n⟨2⟩\n}",
        ("if", true) => "if ⟨1:condition⟩ then\n⟨2⟩\nend",
        ("for", true) => "for ⟨1:i⟩ = 1, ⟨2:count⟩ do\n⟨3⟩\nend",
        ("pairs", true) => "for ⟨1:key⟩, ⟨2:value⟩ in pairs(⟨3:table⟩) do\n⟨4⟩\nend",
        ("while", true) => "while ⟨1:condition⟩ do\n⟨2⟩\nend",
        ("repeat", true) => "repeat\n⟨1⟩\nuntil ⟨2:condition⟩",
        ("do", true) => "do\n⟨1⟩\nend",
        ("function", true) => "function ⟨1:name⟩(⟨2:params⟩)\n⟨3⟩\nend",
        ("local", true) => "local ⟨1:name⟩ = ⟨2:value⟩",
        ("localfunction", true) => "local function ⟨1:name⟩(⟨2:params⟩)\n⟨3⟩\nend",
        _ => return None,
    })
}

pub(super) fn snippet_names(lua: bool) -> &'static [&'static str] {
    if lua {
        &["if", "for", "pairs", "while", "repeat", "do", "function", "local", "localfunction"]
    } else {
        &["if", "for", "while", "do", "state"]
    }
}

/// A snippet's body for `name`: lines after the first take `indent`.
pub(super) fn expand(name: &str, lua: bool, indent: &str) -> Option<SnippetText> {
    let template = snippet_template(name, lua)?;
    let mut body = String::new();
    let mut stops = Vec::new();
    let mut chars = 0usize;
    for (line_no, line) in template.split('\n').enumerate() {
        if line_no > 0 {
            body.push('\n');
            body.push_str(indent);
            chars += 1 + indent.chars().count();
        }
        let mut rest = line;
        while let Some(open) = rest.find('⟨') {
            let head = &rest[..open];
            body.push_str(head);
            chars += head.chars().count();
            let Some(close) = rest[open..].find('⟩') else { break };
            let inside = &rest[open + '⟨'.len_utf8()..open + close];
            let (number, default) = match inside.split_once(':') {
                Some((n, d)) => (n.parse::<usize>().unwrap_or(0), d),
                None => (inside.parse::<usize>().unwrap_or(0), ""),
            };
            body.push_str(default);
            stops.push((number, chars..chars + default.chars().count()));
            chars += default.chars().count();
            rest = &rest[open + close + '⟩'.len_utf8()..];
        }
        body.push_str(rest);
        chars += rest.chars().count();
    }
    Some(SnippetText { body, stops })
}

/// One document's active snippet fill: placeholder ranges in char indexes
/// of the source, walked in number order.
pub(super) struct SnippetSession {
    stops: Vec<Range<usize>>,
    order: Vec<usize>,
    step: usize,
    end: usize,
}

impl SnippetSession {
    /// Start a fill for a body inserted at `base`; the first placeholder
    /// (by number) is the range to select.
    pub(super) fn begin(text: &SnippetText, base: usize) -> (Self, Range<usize>) {
        let stops: Vec<Range<usize>> = text.stops.iter().map(|(_, range)| base + range.start..base + range.end).collect();
        let mut order: Vec<usize> = (0..stops.len()).collect();
        order.sort_by_key(|&i| text.stops[i].0);
        let selected = order.first().map_or(base..base, |&i| stops[i].clone());
        (
            Self {
                end: base + text.body.chars().count(),
                stops,
                order,
                step: 0,
            },
            selected,
        )
    }

    fn current(&self) -> Range<usize> {
        self.order.get(self.step).map_or(self.end..self.end, |&i| self.stops[i].clone())
    }

    /// Tab: the next placeholder, or None when the fill ends here.
    pub(super) fn next(&mut self) -> Option<Range<usize>> {
        if self.step + 1 < self.order.len() {
            self.step += 1;
            Some(self.current())
        } else {
            None
        }
    }

    /// Shift+Tab: the previous placeholder, clamped at the first.
    pub(super) fn prev(&mut self) -> Range<usize> {
        self.step = self.step.saturating_sub(1);
        self.current()
    }

    pub(super) fn finish_at(&self) -> usize {
        self.end
    }

    /// One edit replaced `edit` with `added` characters: shift every
    /// range so typing inside a placeholder stretches it and edits
    /// before it move it.
    pub(super) fn adjust(&mut self, edit: Range<usize>, added: usize) {
        let delta = added as isize - (edit.end - edit.start) as isize;
        let shift = |pos: usize, is_end: bool| -> usize {
            if is_end {
                if pos <= edit.start {
                    pos
                } else if pos >= edit.end {
                    pos.saturating_add_signed(delta)
                } else {
                    edit.start + added
                }
            } else if pos <= edit.start {
                pos
            } else if pos >= edit.end {
                pos.saturating_add_signed(delta)
            } else {
                edit.start
            }
        };
        for stop in &mut self.stops {
            // An empty placeholder exactly at a pure insertion point
            // grows to cover the inserted text; the end-boundary rule
            // above still applies to nonempty placeholders.
            if stop.start == stop.end && edit.start == edit.end && stop.start == edit.start {
                *stop = stop.start..stop.start + added;
                continue;
            }
            let start = shift(stop.start, false);
            let end = shift(stop.end, true).max(start);
            *stop = start..end;
        }
        self.end = if edit.is_empty() && self.end == edit.start {
            self.end + added
        } else {
            shift(self.end, true)
        };
    }
}

// --- reading-aid helpers ---

/// Whole tab levels in a line's leading indent: spaces count one column,
/// a tab advances to the next stop of `tab`.
pub(super) fn indent_levels(line: &str, tab: usize) -> usize {
    let tab = tab.max(1);
    let mut column = 0usize;
    for c in line.chars() {
        match c {
            ' ' => column += 1,
            '\t' => column += super::indent::next_stop(column, tab),
            _ => break,
        }
    }
    column / tab
}

/// The changed lines between `baseline` and `shown`, as a line range in
/// `shown` after trimming the common head and tail.
pub(super) fn changed_region(baseline: &str, shown: &str) -> Option<Range<usize>> {
    if baseline == shown {
        return None;
    }
    // No line vectors: this runs per frame while typing, and
    // collecting both texts cost two allocations of every line.
    let base_len = baseline.bytes().filter(|b| *b == b'\n').count() + 1;
    let shown_len = shown.bytes().filter(|b| *b == b'\n').count() + 1;
    let mut head = 0;
    for (a, b) in baseline.split('\n').zip(shown.split('\n')) {
        if a != b {
            break;
        }
        head += 1;
    }
    let limit = base_len.min(shown_len) - head;
    let mut tail = 0;
    for (a, b) in baseline.split('\n').rev().zip(shown.split('\n').rev()).take(limit) {
        if a != b {
            break;
        }
        tail += 1;
    }
    let end = shown_len - tail;
    (head < end).then_some(head..end)
}

/// Zoom arithmetic for the status bar, clamped to the editor's range.
pub(super) fn zoomed(size: f32, delta: i32) -> f32 {
    (size.round() as i32 + delta).clamp(8, 32) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, group: &str) -> Entry {
        Entry {
            name: name.into(),
            group: group.into(),
            data_type: String::new(),
            signature: format!("sig {name}"),
            tooltip: format!("help {name}\nsecond line\nthird line"),
        }
    }

    fn catalogue() -> Vec<Entry> {
        vec![
            entry("integer", "types"),
            entry("string", "types"),
            entry("void", "types"),
            entry("llSay", "functions"),
            entry("llSetTimerEvent", "functions"),
            entry("touch_start", "events"),
            entry("PUBLIC_CHANNEL", "constants"),
            entry("if", "controls"),
            entry("for", "controls"),
            entry("while", "controls"),
            entry("default", "controls"),
        ]
    }

    #[test]
    fn typed_word_needs_two_letters_code_and_no_leading_digit() {
        assert!(typed_word("ll", 1, false).is_none(), "one letter before the caret");
        assert!(typed_word("llS", 3, false).is_some());
        assert!(typed_word("x = 1abc", 8, false).is_none(), "digit-leading");
        assert!(typed_word("// llSa", 7, false).is_none(), "in a comment");
        assert!(typed_word("\"llSa\"", 5, false).is_none(), "in a string");
        assert_eq!(typed_word("ll.Sa", 5, true).map(|t| t.1), Some("ll.Sa".into()));
        assert_eq!(typed_word("llSa", 2, false).map(|t| t.0), Some(0), "mid-word caret");
    }

    #[test]
    fn candidates_order_exact_then_case_then_declared_then_kind() {
        let source = "integer total;\ndefault { state_entry() { integer total_count = 0; tot";
        let found = candidates(source, source.chars().count(), false, &catalogue());
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.first(), Some(&"total"), "the global comes first");
        assert!(found.iter().find(|c| c.name == "total").unwrap().declared);
        assert_eq!(found.iter().find(|c| c.name == "total").unwrap().signature, "integer total");
        assert!(names.contains(&"total_count"), "the local holds in its block");
        // case-insensitive matches trail the same-case ones
        let source = "LLsa";
        let found = candidates(source, 4, false, &catalogue());
        assert_eq!(found.last().map(|c| c.name.as_str()), Some("llSay"));
    }

    #[test]
    fn candidates_respect_lsl_scope_and_hide_state_and_event_names() {
        let source = "\
integer total;
string greet(key resident) { return \"\"; }
default {
    state running {
        touch_start(integer amount) {
            integer local_count = 0;
            if (TRUE) {
                integer inner = 0;
        loc
        tot
            }
        }
    }
}
";
        let found = candidates(source, source.find("tot\n").unwrap() + 3, false, &catalogue());
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"total"), "global");
        let greet = candidates(source, source.find("greet(").unwrap() + 4, false, &catalogue());
        assert!(greet.iter().any(|c| c.name == "greet"), "user function");
        let locals = candidates(source, source.find("loc\n").unwrap() + 3, false, &catalogue());
        assert!(
            locals.iter().any(|c| c.name == "local_count"),
            "outer local in a nested block: {:?}",
            locals.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()
        );
        assert!(!names.contains(&"running"), "state names are not offered");
        assert!(!names.contains(&"touch_start"), "event names are not declared names");
        // a sibling block's local does not hold
        let sibling = "default { state_entry() { integer mine = 0; } timer() { min } }";
        let found = candidates(sibling, sibling.find("min }").unwrap() + 3, false, &catalogue());
        assert!(
            !found.iter().any(|c| c.name == "mine"),
            "sibling local must not leak: {:?}",
            found.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()
        );
        // a local does not hold before its declaration
        let before = "default { state_entry() { loc; integer local_count = 0; } }";
        let found = candidates(before, before.find("loc;").unwrap() + 3, false, &catalogue());
        assert!(!found.iter().any(|c| c.name == "local_count"));
        // parameters hold inside their block, a void parameter does not exist
        let params = "string greet(key resident, void) { res";
        let found = candidates(params, params.len(), false, &catalogue());
        assert!(found.iter().any(|c| c.name == "resident"));
        assert_eq!(found.iter().find(|c| c.name == "resident").unwrap().signature, "key resident");
        // a condition header gives its block no parameters
        let cond = "default { state_entry() { if (TRUE) { tot } } }";
        let found = candidates(cond, cond.find("tot").unwrap() + 3, false, &catalogue());
        assert!(!found.iter().any(|c| c.name == "total"), "no global declared here");
    }

    #[test]
    fn candidates_include_for_initialisers_and_script_words() {
        let source = "default { state_entry() { for (integer i = 0; i < 3; ++i) { llSa } } }";
        let found = candidates(source, source.find("llSa").unwrap() + 4, false, &catalogue());
        assert!(found.iter().any(|c| c.name == "llSay"));
        // the loop variable holds in the body (typed first letters "i" need
        // two letters, so check with a longer prefix instead)
        let source = "default { state_entry() { for (integer idx = 0; idx < 3; ++idx) { id } } }";
        let found = candidates(source, source.find("id }").unwrap() + 2, false, &catalogue());
        assert!(found.iter().any(|c| c.name == "idx"), "for-initialiser local");
        // …but not after the loop: its scope is the loop body.
        let source = "default { state_entry() { for (integer idx = 0; idx < 3; ++idx) { } id } }";
        let found = candidates(source, source.find("id }").unwrap() + 2, false, &catalogue());
        assert!(
            !found.iter().any(|c| c.name == "idx"),
            "for-initialiser does not leak past the loop"
        );
        // script words: code only, once, never catalogue or declared names
        let source = "integer total;\ndefault { state_entry() { total = total_value; tot";
        let found = candidates(source, source.chars().count(), false, &catalogue());
        let words: Vec<&str> = found.iter().filter(|c| c.kind == Kind::Word).map(|c| c.name.as_str()).collect();
        assert_eq!(words, ["total_value"]);
        // a word in a comment is no candidate
        let source = "// total_value\ndefault { state_entry() { tot";
        let found = candidates(source, source.chars().count(), false, &catalogue());
        assert!(!found.iter().any(|c| c.name == "total_value"));
    }

    #[test]
    fn candidates_deduplicate_and_cap_at_64() {
        let mut entries = catalogue();
        for n in 0..80 {
            entries.push(entry(&format!("llWord{n:02}"), "functions"));
        }
        let found = candidates("llWord", 6, false, &entries);
        assert_eq!(found.len(), 64);
        let mut names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 64, "no duplicates");
    }

    #[test]
    fn slua_candidates_use_locals_and_function_scopes() {
        let source = "\
local count = 0
local function greet(resident)
    local inner = 1
    cou
end
function top_level()
    inn
end
";
        let found = candidates(source, source.find("cou\n").unwrap() + 3, true, &catalogue());
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"count"), "file local before the caret");
        let after = format!("{source}gree");
        let greet = candidates(&after, after.chars().count(), true, &catalogue());
        assert!(greet.iter().any(|c| c.name == "greet"), "local function");
        assert!(!names.contains(&"inner"), "a different local does not match the prefix");
        assert!(
            !names.contains(&"top_level"),
            "file function declares under its own name prefix only"
        );
        let inner = candidates(source, source.find("inn\n").unwrap() + 3, true, &catalogue());
        assert!(
            !inner.iter().any(|c| c.name == "inner"),
            "the first function's local must not hold in the second: {:?}",
            inner.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()
        );
        let params = "local function greet(resident)\n    res\nend\n";
        let found = candidates(params, params.find("res\n").unwrap() + 3, true, &catalogue());
        assert!(found.iter().any(|c| c.name == "resident"), "parameter holds inside");
        assert!(
            found.iter().find(|c| c.name == "resident").unwrap().signature.is_empty(),
            "SLua parameters show no detail"
        );
    }

    #[test]
    fn bare_lsl_function_at_file_scope_is_declared_with_its_parameters() {
        let source = "greet(string who) { return who; }\ndefault\n{\n    state_entry()\n    {\n        gre\n    }\n}\n";
        let at = source.find("gre\n").unwrap() + 3;
        let found = candidates(source, at, false, &catalogue());
        let greet = found.iter().find(|c| c.name == "greet").expect("the bare function");
        assert!(greet.declared && greet.is_function, "bare header counts as a function");
        assert_eq!(greet.signature, "greet(string who)");
        let decl = declaration_at(source, source.find("greet(").unwrap() + 2, false, &catalogue()).expect("its declaration");
        assert_eq!(decl.signature, "greet(string who)");
        assert_eq!(decl.range.start, source.find("greet(").unwrap());
    }

    #[test]
    fn slua_loop_do_is_one_scope_and_its_locals_end_at_end() {
        let inside = "local function f()\n    for idx = 1, 3 do\n        local loop_local = idx\n        loo\n    end\nend\n";
        let found = candidates(inside, inside.find("loo\n").unwrap() + 3, true, &catalogue());
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"loop_local"), "loop local inside: {names:?}");
        let idx_at = "local function f()\n    for idx = 1, 3 do\n        idx\n    end\nend\n";
        let found = candidates(idx_at, idx_at.find("idx\n").unwrap() + 3, true, &catalogue());
        assert!(found.iter().any(|c| c.name == "idx"), "the loop variable holds in the body");
        // after the loop's single `end` neither holds: the `do` took no
        // second scope for that `end` to close
        let after = "local function f()\n    for idx = 1, 3 do\n        local loop_local = idx\n    end\n    loop\nend\n";
        let found = candidates(after, after.find("loop\n").unwrap() + 4, true, &catalogue());
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert!(!names.contains(&"loop_local"), "loop local ended: {names:?}");
        assert!(!names.contains(&"idx"), "loop variable ended");
        let after_while = "local function f()\n    while ready do\n        local while_local = 1\n    end\n    while_local\nend\n";
        let at = after_while.rfind("while_local").unwrap() + "while_local".len();
        let found = candidates(after_while, at, true, &catalogue());
        assert!(!found.iter().any(|c| c.name == "while_local"), "while local ended at end");
    }

    #[test]
    fn slua_sibling_branches_do_not_share_locals() {
        let source = "local function f(c)\n    if c then\n        local branch_a = 1\n        bra\n    elseif c then\n        bra\n    else\n        bra\n    end\nend\n";
        let spots: Vec<usize> = source.match_indices("bra\n").map(|(at, _)| at + 3).collect();
        assert_eq!(spots.len(), 3);
        let first = candidates(source, spots[0], true, &catalogue());
        assert!(first.iter().any(|c| c.name == "branch_a"), "own branch holds it");
        for spot in &spots[1..] {
            let found = candidates(source, *spot, true, &catalogue());
            assert!(
                !found.iter().any(|c| c.name == "branch_a"),
                "sibling branches share no locals: {:?}",
                found.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn slua_if_expression_steals_no_end_and_repeat_ends_at_until() {
        let source = "\
// if-expressions ...
local function f(c)\n    local chosen = if c then good_value else other_value\n    local after_expr = chosen\n    after\nend\nlocal tail_local = 1\ntai\n";
        let found = candidates(source, source.find("after\n").unwrap() + 5, true, &catalogue());
        assert!(found.iter().any(|c| c.name == "after_expr"), "after the expression still inside");
        let found = candidates(source, source.find("tai\n").unwrap() + 3, true, &catalogue());
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"tail_local"), "file local after the function");
        assert!(!names.contains(&"after_expr"), "the function's end closed the function: {names:?}");
        let source = "local function f()\n    repeat\n        local tick = 1\n        tic\n    until tick > 0\n    tic\nend\n";
        let spots: Vec<usize> = source.match_indices("tic\n").map(|(at, _)| at + 3).collect();
        let inside = candidates(source, spots[0], true, &catalogue());
        assert!(inside.iter().any(|c| c.name == "tick"), "repeat local inside");
        let after = candidates(source, spots[1], true, &catalogue());
        assert!(!after.iter().any(|c| c.name == "tick"), "repeat local ends at until");
        let in_condition = source.find("until tick").unwrap() + "until tick".len();
        let found = candidates(source, in_condition, true, &catalogue());
        assert!(found.iter().any(|c| c.name == "tick"), "repeat local holds in the until condition");
        assert!(
            declaration_at(source, in_condition - 1, true, &catalogue()).is_some(),
            "and resolves there"
        );
        // a condition wrapped over lines: the local still holds inside it
        let source = "local function f()\n    repeat\n        local tick = 1\n    until (\n        tick > 0\n    )\n    tic\nend\n";
        let in_condition = source.find("tick >").unwrap() + "tick".len();
        assert!(
            declaration_at(source, in_condition - 1, true, &catalogue()).is_some(),
            "repeat local holds in a wrapped condition"
        );
        let after = candidates(source, source.rfind("tic\n").unwrap() + 3, true, &catalogue());
        assert!(!after.iter().any(|c| c.name == "tick"), "and ends after it");
        // a declaration right after the condition, on the same line, is
        // outside the repeat scope
        let source = "repeat local tick = 1 until tick > 0 local after = 2\nafter\n";
        let found = candidates(source, source.rfind("after").unwrap() + 5, true, &catalogue());
        assert!(
            found.iter().any(|c| c.name == "after"),
            "the same-line local after the condition holds later"
        );
        assert!(declaration_at(source, source.rfind("after").unwrap() + 2, true, &catalogue()).is_some());
    }

    #[test]
    fn candidates_offer_the_shadowing_local_not_the_shadowed_function() {
        let source = "string greet(string who) { return who; }\ndefault { state_entry() { integer greet = 3; gre } }";
        let found = candidates(source, source.find("gre }").unwrap() + 3, false, &catalogue());
        let greet = found.iter().find(|c| c.name == "greet").expect("greet offered");
        assert_eq!(greet.kind, Kind::Variable, "the visible local wins");
        assert_eq!(greet.signature, "integer greet");
        assert!(!greet.is_function);
    }

    #[test]
    fn concatenation_does_not_join_a_name() {
        let source = "local greet = 1\nlocal message = \"x\"..greet\n";
        let at = source.find("..greet").unwrap() + "..greet".len();
        let found = candidates(source, at, true, &catalogue());
        assert!(found.iter().any(|c| c.name == "greet"), "greet after .. still completes");
        let decl = declaration_at(source, at - 1, true, &catalogue()).expect("greet resolves");
        assert_eq!(decl.range.start, source.find("greet =").unwrap());
        let joined = "local t = {}\nlocal v = t.greet\n";
        let at = joined.find("t.greet").unwrap() + "t.greet".len();
        assert_eq!(
            typed_word_min(joined, at, true, 0, false).map(|t| t.1),
            Some("t.greet".into()),
            "member access still joins"
        );
    }

    #[test]
    fn declaration_prefers_the_latest_preceding_in_the_same_block() {
        let source = "default { state_entry() { integer shade = 0; shade; string shade = \"\"; shade; } }";
        let first_use = source.find("shade;").unwrap() + 2;
        let first = declaration_at(source, first_use, false, &catalogue()).expect("first shade");
        assert_eq!(first.signature, "integer shade");
        let second_use = first_use + source[first_use..].find("shade;").unwrap() + 2;
        let second = declaration_at(source, second_use, false, &catalogue()).expect("second shade");
        assert_eq!(second.signature, "string shade", "the shadowing declaration wins after it");
        assert!(second.range.start > first.range.start);
    }

    #[test]
    fn snippets_expand_with_indent_and_numbered_defaults() {
        let text = expand("if", false, "    ").unwrap();
        assert_eq!(text.body, "if (condition)\n    {\n    \n    }");
        assert_eq!(text.stops, vec![(1, 4..13), (2, 25..25)]);
        let text = expand("for", true, "\t").unwrap();
        assert_eq!(text.body, "for i = 1, count do\n\t\n\tend");
        let text = expand("localfunction", true, "").unwrap();
        assert_eq!(text.body, "local function name(params)\n\nend");
        assert!(expand("nope", false, "").is_none());
        let text = expand("do", false, "  ").unwrap();
        assert_eq!(text.body, "do\n  {\n  \n  } while (condition);");
    }

    #[test]
    fn snippet_fill_walks_placeholders_and_tracks_edits() {
        let text = expand("for", false, "    ").unwrap();
        let (mut session, first) = SnippetSession::begin(&text, 10);
        assert_eq!(first, 10 + text.stops[0].1.start..10 + text.stops[0].1.end);
        // typing inside the selected placeholder stretches it
        session.adjust(first.start + 1..first.start + 1, 3);
        assert_eq!(session.next(), Some(session.stops[session.order[1]].clone()));
        // an edit before the stops shifts them
        let before = session.current();
        session.adjust(0..0, 5);
        assert_eq!(session.current(), before.start + 5..before.end + 5);
        // a pure insertion inside a placeholder stretches it by the
        // inserted length only; at its very end it leaves it unchanged
        let (mut inserted, _) = SnippetSession::begin(&text, 0);
        let count = inserted.stops[inserted.order[0]].clone();
        inserted.adjust(count.start + 2..count.start + 2, 4);
        assert_eq!(inserted.stops[inserted.order[0]], count.start..count.end + 4);
        let (mut at_end, _) = SnippetSession::begin(&text, 0);
        at_end.adjust(count.end..count.end, 4);
        assert_eq!(at_end.stops[at_end.order[0]], count, "an end at the insertion point stays put");
        // completion accepted into an empty placeholder grows it over the inserted text
        let (mut filled, _) = SnippetSession::begin(&text, 0);
        let body = filled.stops[filled.order[1]].clone();
        assert!(body.is_empty(), "the body placeholder starts empty");
        filled.adjust(body.start..body.start, 1);
        assert_eq!(filled.stops[filled.order[1]], body.start..body.start + 1);
        // Shift+Tab clamps at the first placeholder
        session.prev();
        session.prev();
        assert_eq!(session.step, 0);
        // Tab on the last ends the fill at the body's end
        session.next();
        session.next();
        assert_eq!(session.next(), None);
        assert_eq!(session.finish_at(), 10 + text.body.chars().count() + 3 + 5);
    }

    #[test]
    fn popup_selection_wraps_and_acceptance_opens_calls() {
        let mut popup = Popup {
            start: 0,
            before: "ll".into(),
            items: vec![
                Candidate::bare("llA".into(), Kind::Function),
                Candidate::bare("llB".into(), Kind::Word),
            ],
            selected: 0,
        };
        popup.move_by(false);
        assert_eq!(popup.selected, 1, "up from the first wraps to the last");
        popup.move_by(true);
        assert_eq!(popup.selected, 0);
        let call = Candidate {
            is_function: true,
            ..Candidate::bare("llSay".into(), Kind::Function)
        };
        assert_eq!(accepted_text(&call, None), "llSay(");
        assert_eq!(accepted_text(&call, Some('(')), "llSay");
        assert_eq!(accepted_text(&call, Some(' ')), "llSay(");
        let plain = Candidate::bare("integer".into(), Kind::Type);
        assert_eq!(accepted_text(&plain, None), "integer");
    }

    #[test]
    fn band_height_fits_what_there_is_to_show() {
        let bare = Candidate::bare("total_value".into(), Kind::Word);
        assert_eq!(band_height(&bare), 0.0, "a script word leaves no empty band");
        let typed = Candidate {
            signature: "integer total".into(),
            ..Candidate::bare("total".into(), Kind::Variable)
        };
        assert_eq!(band_height(&typed), 22.0);
        let documented = entry("llSay", "functions");
        let candidate = candidates("llSa", 4, false, &[documented]).pop().expect("llSay offered");
        assert_eq!(band_height(&candidate), 58.0);
        // the script's own functions carry their parameters
        let source = "string greet(key resident) { return \"\"; }\ngree";
        let greet = candidates(source, source.len(), false, &catalogue())
            .into_iter()
            .find(|c| c.name == "greet")
            .expect("the user function is offered");
        assert_eq!(greet.signature, "string greet(key resident)");
        let source = "local function greet(resident) end\ngree";
        let greet = candidates(source, source.len(), true, &catalogue())
            .into_iter()
            .find(|c| c.name == "greet")
            .expect("the local function is offered");
        assert_eq!(greet.signature, "local function greet(resident)");
    }

    #[test]
    fn manual_completion_relaxes_only_the_letter_count() {
        assert_eq!(typed_word_min("llSay", 0, false, 0, false).map(|t| t.1), Some(String::new()));
        assert_eq!(typed_word_min("llSay", 1, false, 0, false).map(|t| t.1), Some("l".into()));
        assert!(
            typed_word_min("1abc", 2, false, 0, false).is_none(),
            "digit-leading still never opens"
        );
        assert!(typed_word_min("// abc", 4, false, 0, false).is_none(), "in a comment");
        assert!(typed_word_min("\"abc\"", 2, false, 0, false).is_none(), "in a string");
        // an empty prefix offers the full ordered list, capped as today
        let source = "integer total;\ndefault { state_entry() { ";
        let found = candidates_min(source, source.len(), false, &catalogue(), 0, false, false);
        assert_eq!(found.first().map(|c| c.name.as_str()), Some("total"), "declared names first");
        assert!(found.len() > 5 && found.len() <= 64);
        let one = candidates_min(
            "integer total;\ndefault { state_entry() { t",
            "integer total;\ndefault { state_entry() { t".len(),
            false,
            &catalogue(),
            0,
            false,
            false,
        );
        assert!(one.iter().any(|c| c.name == "total"));
    }

    #[test]
    fn preprocessor_names_complete_only_when_enabled() {
        // directive names inside a directive line
        let on = candidates_min("#inc", 4, false, &catalogue(), 0, true, true);
        assert!(
            on.iter().any(|c| c.name == "include"),
            "the directive completes: {:?}",
            on.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()
        );
        let off = candidates_min("#inc", 4, false, &catalogue(), 0, false, false);
        assert!(off.is_empty(), "nothing completes in a directive while disabled");
        // switch is a candidate only when switches are on
        let on = candidates_min("sw", 2, false, &catalogue(), 2, true, true);
        let switch = on.iter().find(|c| c.name == "switch").expect("switch offered");
        assert!(switch.is_function, "accepting it opens the call");
        let off = candidates_min("sw", 2, false, &catalogue(), 2, true, false);
        assert!(
            !off.iter().any(|c| c.name == "switch"),
            "no switch candidate without the switches option"
        );
        // this source's own #define names, as constants
        let source = "#define CHANNEL 0\nCHAN";
        let on = candidates_min(source, source.len(), false, &catalogue(), 2, true, true);
        let channel = on.iter().find(|c| c.name == "CHANNEL").expect("the macro is offered");
        assert_eq!(channel.kind, Kind::Constant);
        assert_eq!(channel.signature, "#define CHANNEL");
        let off = candidates_min(source, source.len(), false, &catalogue(), 2, false, false);
        assert!(!off.iter().any(|c| c.name == "CHANNEL"), "no macro candidate while disabled");
    }

    #[test]
    fn declaration_lookup_finds_holding_names_by_scope() {
        let source = "\
integer total;
string greet(key resident) { return \"\"; }
default {
    state_entry() {
        integer local_count = 0;
        total = local_count + resident;
    }
}
";
        let at = |needle: &str, from: usize| source[from..].find(needle).map(|i| from + i).unwrap() + 1;
        let total_use = at("total = local_count", 0);
        let decl = declaration_at(source, total_use, false, &catalogue()).expect("the global");
        assert_eq!(decl.signature, "integer total");
        assert_eq!(&source[decl.range.clone()], "total");
        let local_use = at("local_count +", 0);
        let decl = declaration_at(source, local_use, false, &catalogue()).expect("the local");
        assert_eq!(decl.signature, "integer local_count");
        // the parameter holds only inside its function: there is no use of
        // it in the source above, so hover its own name instead
        let resident_at = source.find("resident").unwrap() + 2;
        let decl = declaration_at(source, resident_at, false, &catalogue()).expect("the parameter itself");
        assert_eq!(decl.signature, "key resident");
        let greet_at = source.find("greet(").unwrap() + 2;
        let decl = declaration_at(source, greet_at, false, &catalogue()).expect("the function itself");
        assert_eq!(decl.signature, "string greet(key resident)");
        // out of scope: a sibling block's local
        let sibling = "default { state_entry() { integer mine = 0; } timer() { mine; } }";
        let mine_at = sibling.rfind("mine;").unwrap() + 1;
        assert!(declaration_at(sibling, mine_at, false, &catalogue()).is_none());
        // catalogue words are not declarations of the script
        let say_at = source.find("total =").unwrap();
        assert!(declaration_at(source, say_at + 2, false, &catalogue()).is_some());
    }

    #[test]
    fn declaration_lookup_slua_variants() {
        let source = "\
local count = 0
local function greet(resident)
    return resident + count
end
";
        let count_use = source.find("return resident").unwrap() + "return resident + ".len() + 1;
        let decl = declaration_at(source, count_use, true, &catalogue()).expect("the file local");
        assert_eq!(decl.signature, "local count");
        let resident_use = source.find("resident +").unwrap() + 2;
        let decl = declaration_at(source, resident_use, true, &catalogue()).expect("the parameter");
        assert_eq!(decl.signature, "resident", "nothing extra for a parameter");
        let greet_use = source.find("greet(").unwrap() + 2;
        let decl = declaration_at(source, greet_use, true, &catalogue()).expect("the local function");
        assert_eq!(decl.signature, "local function greet(resident)");
        // a local of another function does not hold here
        let source = "local function a()\n    local inner = 1\nend\nlocal function b()\n    inner\nend\n";
        let inner_at = source.rfind("inner").unwrap() + 1;
        assert!(declaration_at(source, inner_at, true, &catalogue()).is_none());
    }

    #[test]
    fn help_preview_joins_two_lines_and_marks_the_cut() {
        assert_eq!(help_preview(""), "");
        assert_eq!(help_preview("one"), "one");
        assert_eq!(help_preview("one\n\ntwo\nthree"), "one two…");
        assert_eq!(help_preview("one\ntwo"), "one two");
    }

    #[test]
    fn indent_levels_count_whole_tab_levels() {
        assert_eq!(indent_levels("        code", 4), 2);
        assert_eq!(indent_levels("       code", 4), 1);
        assert_eq!(indent_levels("\tcode", 4), 1);
        assert_eq!(indent_levels("\t code", 4), 1);
        assert_eq!(indent_levels(" \tcode", 2), 1);
        assert_eq!(indent_levels("\t\tcode", 2), 2);
        assert_eq!(indent_levels("\t\tcode", 8), 2);
        assert_eq!(indent_levels("code", 4), 0);
        assert_eq!(indent_levels("   code", 8), 0);
    }

    #[test]
    fn changed_region_trims_the_common_head_and_tail() {
        assert_eq!(changed_region("a\nb\nc", "a\nb\nc"), None);
        assert_eq!(changed_region("a\nb\nc", "a\nB\nc"), Some(1..2), "tail edit");
        assert_eq!(changed_region("a\nb\nc\nd", "a\nx\ny\nb\nc\nd"), Some(1..3), "mid insertion");
        assert_eq!(changed_region("a\nb\nc\nd", "a\nd"), None, "pure deletion marks no shown line");
        assert_eq!(changed_region("a\nb", "A\nb"), Some(0..1), "first line");
        assert_eq!(changed_region("a\nb", "a\nb\nc"), Some(2..3), "appended line");
        assert_eq!(changed_region("", "x"), Some(0..1));
    }

    #[test]
    fn zoom_steps_and_clamps() {
        assert_eq!(zoomed(13.0, 1), 14.0);
        assert_eq!(zoomed(13.0, -1), 12.0);
        assert_eq!(zoomed(8.0, -1), 8.0);
        assert_eq!(zoomed(32.0, 1), 32.0);
        assert_eq!(zoomed(13.4, 1), 14.0);
    }
}
