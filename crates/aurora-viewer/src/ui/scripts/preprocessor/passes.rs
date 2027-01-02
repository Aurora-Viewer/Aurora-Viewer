//! Conservative LSL source-to-source optimizations for the generated
//! (uploaded) script, ten passes: single-use helper inlining, constant
//! globals, pure builtin folding, constant folding with dead-branch
//! removal, local constants, default initializers, redundant casts,
//! integer `++`/`--` rewriting, unused-code removal (in `lsl.rs`) and
//! name shortening.
//!
//! Every pass works on the code tokens of the already expanded and
//! dialect-lowered source (see `process` in this module's parent for the
//! order). A pass rewrites only what its analysis can prove safe for the
//! target: anything it cannot establish — an unparseable script, an
//! ambiguous binding, a side-effectful argument — is left untouched, and
//! a parse failure leaves the whole pass inert. Rewrites are span edits
//! on the source text, so text outside an edit (comments, line markers,
//! string contents) survives, which keeps origin mapping for compiler
//! diagnostics intact. The user's editable source is never rewritten:
//! these passes run on the generated text only.
//!
//! This code is original Aurora work; no code is ported here. During
//! development its transformations were informed by Sekkmer's lsl-lsp
//! project (https://github.com/Sekkmer/lsl-lsp, MIT) and checked
//! against its offline CLI output; no code, comments or structure
//! from that project is included. The pass option names follow the
//! labels of Firestorm's script-preprocessor optimizer (Settings in
//! the script editor); the names are labels only — no code, text or
//! structure is taken from Firestorm.

use super::lex::{self, Kind, Token};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const TYPES: [&str; 8] = ["integer", "float", "string", "key", "vector", "rotation", "quaternion", "list"];
const KEYWORDS: [&str; 16] = [
    "if", "else", "for", "while", "do", "return", "break", "continue", "switch", "case", "default", "state", "jump", "void", "true",
    "false",
];

/// A deletion span pulled back over spaces and tabs, so removing
/// ` = 0` leaves `integer a;`, not `integer a ;`.
fn span_start_trimmed(source: &str, mut start: usize) -> usize {
    while start > 0 && matches!(source.as_bytes()[start - 1], b' ' | b'\t') {
        start -= 1;
    }
    start
}

/// Whether the job deadline (threaded from the preprocessor worker)
/// has passed; loop passes return their current text then, which is
/// still a valid, partially optimized script.
fn past_deadline(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|d| Instant::now() >= d)
}

fn is_type(text: &str) -> bool {
    TYPES.contains(&text)
}

fn is_name(token: &Token) -> bool {
    token.kind == Kind::Word && !is_type(&token.text) && !KEYWORDS.contains(&token.text.as_str())
}

/// A span replacement on the source, in byte offsets.
type Edit = (usize, usize, String);

/// Apply edits back to front semantics in one forward build, declining
/// (returning `None`) on overlaps or an oversized result. A space is
/// inserted where a replacement would merge with its neighbours into a
/// different token (`a-` followed by `-1`, a word followed by a word).
fn apply_edits(source: &str, mut edits: Vec<Edit>) -> Option<String> {
    edits.sort_by_key(|e| e.0);
    let mut output = String::with_capacity(source.len());
    let mut at = 0usize;
    let mut last_end = 0usize;
    for (start, end, replacement) in &edits {
        if *start < last_end || *end < *start || *end > source.len() {
            return None;
        }
        output.push_str(&source[at..*start]);
        let left = output.chars().last();
        let right = source[*end..].chars().next();
        let wordish = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        let symbolish = |c: char| {
            matches!(
                c,
                '+' | '-' | '*' | '/' | '%' | '=' | '<' | '>' | '!' | '&' | '|' | '^' | '~' | '?' | ':'
            )
        };
        let before_ok = |l: char, r: char| !(wordish(l) && wordish(r)) && !(symbolish(l) && symbolish(r));
        if let Some(l) = left {
            let first = replacement.chars().next().or(right);
            if let Some(r) = first
                && !before_ok(l, r)
            {
                output.push(' ');
            }
        }
        output.push_str(replacement);
        if let Some(l) = replacement.chars().last().or(left)
            && let Some(r) = right
            && !before_ok(l, r)
        {
            output.push(' ');
        }
        at = *end;
        last_end = *end;
        if output.len() > aurora_net::scripts::MAX_SOURCE {
            return None;
        }
    }
    output.push_str(&source[at..]);
    (output.len() <= aurora_net::scripts::MAX_SOURCE).then_some(output)
}

// ---------------------------------------------------------------------------
// Analysis: declarations, scopes and name resolution over code tokens.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeclKind {
    Global,
    Param,
    Local,
}

#[derive(Clone, Debug)]
struct Init {
    eq_tok: usize,
    first: usize,
    last: usize,
}

#[derive(Clone, Debug)]
struct Decl {
    name: String,
    ty: String,
    kind: DeclKind,
    name_tok: usize,
    /// The `;` token of the declaration statement.
    stmt_end_tok: usize,
    stmt_start_tok: usize,
    init: Option<Init>,
    /// The enclosing callable body, for params and locals.
    func: Option<usize>,
    scope_start: usize,
    scope_end: usize,
    ambiguous: bool,
    /// Declared in a `for` header: its `;` is the header separator, so
    /// the declaration statement must never be deleted.
    in_for: bool,
    multi: bool,
}

#[derive(Clone, Debug)]
struct Body {
    name: Option<String>,
    name_tok: Option<usize>,
    ret_ty: Option<String>,
    params: Vec<usize>,
    open: usize,
    close: usize,
    start_tok: usize,
    is_event: bool,
}

#[derive(Default)]
struct Analysis {
    decls: Vec<Decl>,
    bodies: Vec<Body>,
    brace_match: HashMap<usize, usize>,
    paren_match: HashMap<usize, usize>,
    bracket_match: HashMap<usize, usize>,
    event_names: HashSet<String>,
    state_names: HashSet<String>,
    /// Decl ids by name, so resolution only visits same-name decls.
    by_name: HashMap<String, Vec<usize>>,
    /// Non-event body ids by function name.
    funcs_by_name: HashMap<String, Vec<usize>>,
}

fn close_map(tokens: &[Token], left: &str, right: &str) -> Option<HashMap<usize, usize>> {
    let mut map = HashMap::new();
    let mut stack = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        if token.text == left {
            stack.push(i);
        } else if token.text == right {
            let open = stack.pop()?;
            map.insert(open, i);
        }
    }
    stack.is_empty().then_some(map)
}

/// Whether the `<` at `index` opens a vector or rotation literal:
/// it follows an operator or a keyword that introduces an operand,
/// never a value (where `<` is a comparison).
fn angle_opens(tokens: &[Token], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let prev = &tokens[index - 1];
    (prev.kind == Kind::Symbol && !matches!(prev.text.as_str(), ")" | "]" | "++" | "--"))
        || (prev.kind == Kind::Word && matches!(prev.text.as_str(), "return" | "case" | "else" | "do"))
}

/// Nesting depths over code tokens, the one tracker every scanner
/// below shares (`split_commas`, `statement_end`, the local-declaration
/// scan, `statement_semi`, `expr_end`). Angle brackets count only
/// where a `<` begins a primary, so comparisons in an initializer do
/// not swallow the commas of a vector literal.
#[derive(Default, Clone, Copy)]
struct Depths {
    paren: i32,
    bracket: i32,
    brace: i32,
    angle: i32,
}

impl Depths {
    fn all_zero(&self) -> bool {
        self.paren == 0 && self.bracket == 0 && self.brace == 0 && self.angle == 0
    }

    fn step(&mut self, tokens: &[Token], index: usize, at_start: bool) {
        match tokens[index].text.as_str() {
            "(" => self.paren += 1,
            ")" => self.paren -= 1,
            "[" => self.bracket += 1,
            "]" => self.bracket -= 1,
            "{" => self.brace += 1,
            "}" => self.brace -= 1,
            "<" if self.angle == 0 && (at_start || angle_opens(tokens, index)) => self.angle += 1,
            ">" if self.angle > 0 => self.angle -= 1,
            _ => {}
        }
    }
}

/// Split the token range `[start, end)` at top-level commas.
fn split_commas(tokens: &[Token], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let mut depths = Depths::default();
    let mut at = start;
    for i in start..end {
        if tokens[i].text == "," && depths.all_zero() {
            parts.push((at, i));
            at = i + 1;
        } else {
            depths.step(tokens, i, i == start);
        }
    }
    parts.push((at, end));
    parts
}

fn parse_params(
    tokens: &[Token],
    open: usize,
    close: usize,
    analysis: &mut Analysis,
    func: usize,
    body_open: usize,
    body_close: usize,
) -> Option<Vec<usize>> {
    if open + 1 == close {
        return Some(Vec::new());
    }
    let mut params = Vec::new();
    for (start, end) in split_commas(tokens, open + 1, close) {
        if start == end {
            return None;
        }
        if end - start == 1 && (is_type(&tokens[start].text) || tokens[start].text == "void") {
            return None;
        }
        if end - start != 2 || !is_type(&tokens[start].text) || !is_name(&tokens[start + 1]) {
            return None;
        }
        let id = analysis.decls.len();
        analysis.decls.push(Decl {
            name: tokens[start + 1].text.clone(),
            ty: tokens[start].text.clone(),
            kind: DeclKind::Param,
            name_tok: start + 1,
            stmt_end_tok: close,
            stmt_start_tok: start,
            init: None,
            func: Some(func),
            scope_start: body_open,
            scope_end: body_close,
            ambiguous: false,
            in_for: false,
            multi: false,
        });
        params.push(id);
    }
    Some(params)
}

fn parse_container(tokens: &[Token], open: usize, analysis: &mut Analysis, depth: usize) -> Option<usize> {
    // States nest only inside `default`; a pasted script with thousands
    // of nested `state x {` must fail the parse, not the worker thread.
    if depth > 64 {
        return None;
    }
    let close = *analysis.brace_match.get(&open)?;
    let mut i = open + 1;
    while i < close {
        if tokens[i].kind == Kind::Word && tokens[i].text == "state" {
            let name_tok = i + 1;
            if tokens.get(name_tok).is_none_or(|t| t.kind != Kind::Word) {
                return None;
            }
            analysis.state_names.insert(tokens[name_tok].text.clone());
            let block = name_tok + 1;
            if tokens.get(block).is_none_or(|t| t.text != "{") {
                return None;
            }
            i = parse_container(tokens, block, analysis, depth + 1)?;
        } else if is_name(&tokens[i]) && tokens.get(i + 1).is_some_and(|t| t.text == "(") {
            let args_close = *analysis.paren_match.get(&(i + 1))?;
            let body_open = args_close + 1;
            if tokens.get(body_open).is_none_or(|t| t.text != "{") {
                return None;
            }
            let body_close = *analysis.brace_match.get(&body_open)?;
            let func = analysis.bodies.len();
            let params = parse_params(tokens, i + 1, args_close, analysis, func, body_open, body_close)?;
            analysis.event_names.insert(tokens[i].text.clone());
            analysis.bodies.push(Body {
                name: Some(tokens[i].text.clone()),
                name_tok: Some(i),
                ret_ty: None,
                params,
                open: body_open,
                close: body_close,
                start_tok: i,
                is_event: true,
            });
            i = body_close + 1;
        } else {
            return None;
        }
    }
    Some(close + 1)
}

/// The token index just past the statement starting at `start`, for
/// computing a `for`-initializer variable's scope. `None` when the
/// shape is not recognized (the caller then marks the name ambiguous).
fn statement_end(
    tokens: &[Token],
    start: usize,
    brace_match: &HashMap<usize, usize>,
    paren_match: &HashMap<usize, usize>,
    depth: usize,
) -> Option<usize> {
    if depth > 64 || start >= tokens.len() {
        return None;
    }
    let text = tokens[start].text.as_str();
    if text == "{" {
        return brace_match.get(&start).map(|close| close + 1);
    }
    if tokens[start].kind == Kind::Word && matches!(text, "if" | "for" | "while") {
        let open = start + 1;
        if tokens.get(open).is_none_or(|t| t.text != "(") {
            return None;
        }
        let close = *paren_match.get(&open)?;
        let mut end = statement_end(tokens, close + 1, brace_match, paren_match, depth + 1)?;
        if text == "if" && tokens.get(end).is_some_and(|t| t.kind == Kind::Word && t.text == "else") {
            end = statement_end(tokens, end + 1, brace_match, paren_match, depth + 1)?;
        }
        return Some(end);
    }
    if tokens[start].kind == Kind::Word && text == "do" {
        let end = statement_end(tokens, start + 1, brace_match, paren_match, depth + 1)?;
        if tokens.get(end).is_none_or(|t| t.text != "while") {
            return None;
        }
        let close = *paren_match.get(&(end + 1))?;
        return (tokens.get(close + 1).is_some_and(|t| t.text == ";")).then_some(close + 2);
    }
    if tokens[start].kind == Kind::Word && text == "switch" {
        let open = start + 1;
        let close = *paren_match.get(&open)?;
        return statement_end(tokens, close + 1, brace_match, paren_match, depth + 1);
    }
    let mut depths = Depths::default();
    for i in start..tokens.len() {
        if tokens[i].text == "}" && depths.brace == 0 {
            return None;
        }
        depths.step(tokens, i, i == start);
        if tokens[i].text == ";" && depths.all_zero() {
            return Some(i + 1);
        }
    }
    None
}

fn parse(tokens: &[Token]) -> Option<Analysis> {
    let mut analysis = Analysis {
        brace_match: close_map(tokens, "{", "}")?,
        paren_match: close_map(tokens, "(", ")")?,
        bracket_match: close_map(tokens, "[", "]")?,
        ..Analysis::default()
    };
    let mut i = 0usize;
    let mut saw_default = false;
    while i < tokens.len() {
        if tokens[i].kind == Kind::Word && tokens[i].text == "default" {
            let open = i + 1;
            if tokens.get(open).is_none_or(|t| t.text != "{") {
                return None;
            }
            i = parse_container(tokens, open, &mut analysis, 0)?;
            saw_default = true;
            break;
        }
        let start = i;
        let ty = if is_type(&tokens[i].text) || tokens[i].text == "void" {
            let t = tokens[i].text.clone();
            i += 1;
            Some(t)
        } else {
            None
        };
        if tokens.get(i).is_none_or(|t| t.kind != Kind::Word) {
            return None;
        }
        let name_tok = i;
        let name = tokens[i].text.clone();
        i += 1;
        if tokens.get(i).is_some_and(|t| t.text == "(") {
            if !matches!(ty.as_deref(), None | Some("void")) && !is_type(ty.as_deref().unwrap()) {
                return None;
            }
            let args_close = *analysis.paren_match.get(&i)?;
            let body_open = args_close + 1;
            if tokens.get(body_open).is_none_or(|t| t.text != "{") {
                return None;
            }
            let body_close = *analysis.brace_match.get(&body_open)?;
            let func = analysis.bodies.len();
            let params = parse_params(tokens, i, args_close, &mut analysis, func, body_open, body_close)?;
            analysis.bodies.push(Body {
                name: Some(name),
                name_tok: Some(name_tok),
                ret_ty: ty.filter(|t| t != "void"),
                params,
                open: body_open,
                close: body_close,
                start_tok: start,
                is_event: false,
            });
            i = body_close + 1;
        } else {
            let ty = ty.filter(|t| is_type(t))?;
            let semi = (name_tok + 1..tokens.len()).find(|&k| {
                tokens[k].text == ";" && !split_commas(tokens, name_tok, k).is_empty() && {
                    // a `;` inside brackets or parens is not the end
                    let mut depth = 0i32;
                    for t in &tokens[name_tok..k] {
                        match t.text.as_str() {
                            "(" | "[" | "{" => depth += 1,
                            ")" | "]" | "}" => depth -= 1,
                            _ => {}
                        }
                    }
                    depth == 0
                }
            })?;
            let segments = split_commas(tokens, name_tok, semi);
            let multi = segments.len() > 1;
            for (seg_start, seg_end) in &segments {
                if seg_start >= seg_end || !is_name(&tokens[*seg_start]) {
                    return None;
                }
                let init = if seg_end - seg_start == 1 {
                    None
                } else if tokens[*seg_start + 1].text == "=" && *seg_end > *seg_start + 2 {
                    Some(Init {
                        eq_tok: seg_start + 1,
                        first: seg_start + 2,
                        last: *seg_end,
                    })
                } else {
                    return None;
                };
                analysis.decls.push(Decl {
                    name: tokens[*seg_start].text.clone(),
                    ty: ty.clone(),
                    kind: DeclKind::Global,
                    name_tok: *seg_start,
                    stmt_end_tok: semi,
                    stmt_start_tok: start,
                    init,
                    func: None,
                    scope_start: 0,
                    scope_end: tokens.len(),
                    ambiguous: false,
                    in_for: false,
                    multi,
                });
            }
            i = semi + 1;
        }
    }
    if !saw_default || i != tokens.len() {
        return None;
    }
    // Take the match maps out while locals are discovered (which
    // mutates `decls`), instead of cloning two maps per body.
    let brace_match = std::mem::take(&mut analysis.brace_match);
    let paren_match = std::mem::take(&mut analysis.paren_match);
    discover_locals(tokens, &mut analysis, &brace_match, &paren_match)?;
    analysis.brace_match = brace_match;
    analysis.paren_match = paren_match;
    for (id, decl) in analysis.decls.iter().enumerate() {
        analysis.by_name.entry(decl.name.clone()).or_default().push(id);
    }
    for (id, body) in analysis.bodies.iter().enumerate() {
        if !body.is_event
            && let Some(name) = &body.name
        {
            analysis.funcs_by_name.entry(name.clone()).or_default().push(id);
        }
    }
    Some(analysis)
}

fn discover_locals(
    tokens: &[Token],
    analysis: &mut Analysis,
    brace_match: &HashMap<usize, usize>,
    paren_match: &HashMap<usize, usize>,
) -> Option<()> {
    for func in 0..analysis.bodies.len() {
        let (open, close) = (analysis.bodies[func].open, analysis.bodies[func].close);
        let mut brace_stack = vec![open];
        let mut paren_stack: Vec<usize> = Vec::new();
        let mut j = open + 1;
        while j < close {
            let token = &tokens[j];
            match token.text.as_str() {
                "{" => brace_stack.push(j),
                "}" => {
                    brace_stack.pop();
                }
                "(" => paren_stack.push(j),
                ")" => {
                    paren_stack.pop();
                }
                _ => {}
            }
            if !(token.kind == Kind::Word && is_type(&token.text)) {
                j += 1;
                continue;
            }
            let prev = &tokens[j - 1];
            let prev_ambiguous = prev.text == ")" || (prev.kind == Kind::Word && matches!(prev.text.as_str(), "else" | "do"));
            let boundary = prev_ambiguous || matches!(prev.text.as_str(), "{" | "}" | ";" | ":" | "(") || j == open + 1;
            if !boundary {
                j += 1;
                continue;
            }
            let name_token = tokens.get(j + 1)?;
            if !is_name(name_token) || !matches!(tokens.get(j + 2).map(|t| t.text.as_str()), Some("=" | ";" | ",")) {
                j += 1;
                continue;
            }
            // The declaration statement: up to its `;` at depth zero
            // (the `;` of a `for` header is at depth zero from here).
            let mut semi = None;
            {
                let mut depths = Depths::default();
                for k in j..close {
                    depths.step(tokens, k, k == j);
                    if tokens[k].text == ";" && depths.all_zero() {
                        semi = Some(k);
                        break;
                    }
                }
            }
            let semi = semi?;
            let segments = split_commas(tokens, j + 1, semi);
            // Scope: a `for` initializer covers the loop body; anything
            // else covers its enclosing block.
            let for_open = paren_stack
                .iter()
                .rev()
                .copied()
                .find(|&open_tok| open_tok > 0 && tokens[open_tok - 1].kind == Kind::Word && tokens[open_tok - 1].text == "for");
            let (scope_end, mut ambiguous) = if let Some(for_tok) = for_open {
                let after = paren_match.get(&for_tok).copied().map(|c| c + 1);
                let end = after.and_then(|at| {
                    if tokens.get(at).is_some_and(|t| t.text == "{") {
                        brace_match.get(&at).copied()
                    } else {
                        statement_end(tokens, at, brace_match, paren_match, 0).map(|e| e.saturating_sub(1))
                    }
                });
                match end {
                    Some(end) => (end, false),
                    None => (*brace_match.get(&brace_stack.last().copied().unwrap_or(open))?, true),
                }
            } else {
                let top = *brace_stack.last().unwrap_or(&open);
                (*brace_match.get(&top)?, prev_ambiguous)
            };
            if paren_stack
                .iter()
                .any(|&open_tok| !(open_tok > 0 && tokens[open_tok - 1].kind == Kind::Word && tokens[open_tok - 1].text == "for"))
                && for_open.is_none()
            {
                ambiguous = true;
            }
            let multi = segments.len() > 1;
            for (seg_start, seg_end) in &segments {
                if seg_start >= seg_end || !is_name(&tokens[*seg_start]) {
                    return None;
                }
                let init = if seg_end - seg_start == 1 {
                    None
                } else if tokens[*seg_start + 1].text == "=" && *seg_end > *seg_start + 2 {
                    Some(Init {
                        eq_tok: seg_start + 1,
                        first: seg_start + 2,
                        last: *seg_end,
                    })
                } else {
                    return None;
                };
                analysis.decls.push(Decl {
                    name: tokens[*seg_start].text.clone(),
                    ty: token.text.clone(),
                    kind: DeclKind::Local,
                    name_tok: *seg_start,
                    stmt_end_tok: semi,
                    stmt_start_tok: j,
                    init,
                    func: Some(func),
                    scope_start: *brace_stack.last().unwrap_or(&open),
                    scope_end,
                    ambiguous,
                    in_for: for_open.is_some(),
                    multi,
                });
            }
            j = semi + 1;
            continue;
        }
    }
    Some(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Resolution {
    Decl(usize),
    Ambiguous,
    None,
}

fn containing_body(analysis: &Analysis, index: usize) -> Option<usize> {
    // Bodies are parsed in source order, so their opens ascend.
    let candidate = analysis.bodies.partition_point(|b| b.open < index);
    if candidate == 0 {
        return None;
    }
    let id = candidate - 1;
    let body = &analysis.bodies[id];
    (body.open < index && index < body.close).then_some(id)
}

fn resolve_var(analysis: &Analysis, index: usize, name: &str) -> Resolution {
    let same_name: &[usize] = analysis.by_name.get(name).map_or(&[], Vec::as_slice);
    let body = containing_body(analysis, index);
    if let Some(func) = body {
        let ambiguous_earlier = same_name.iter().any(|&id| {
            let d = &analysis.decls[id];
            d.kind == DeclKind::Local && d.ambiguous && d.func == Some(func) && d.name_tok < index
        });
        let mut best: Option<usize> = None;
        for &id in same_name {
            let decl = &analysis.decls[id];
            if decl.func != Some(func) || !matches!(decl.kind, DeclKind::Param | DeclKind::Local) {
                continue;
            }
            if decl.name_tok <= index && index < decl.scope_end && decl.scope_start <= index {
                let better = match best {
                    None => true,
                    Some(current) => {
                        let cur = &analysis.decls[current];
                        let cur_len = cur.scope_end - cur.scope_start;
                        let len = decl.scope_end - decl.scope_start;
                        len < cur_len || (len == cur_len && decl.name_tok > cur.name_tok)
                    }
                };
                if better {
                    best = Some(id);
                }
            }
        }
        if ambiguous_earlier {
            let definite_later = best.is_some_and(|id| {
                let decl = &analysis.decls[id];
                decl.kind == DeclKind::Local
                    && same_name.iter().all(|&other| {
                        let d = &analysis.decls[other];
                        !(d.kind == DeclKind::Local && d.ambiguous && d.func == Some(func) && d.name_tok < decl.name_tok)
                    })
            });
            if !definite_later {
                return Resolution::Ambiguous;
            }
        }
        if let Some(id) = best {
            return Resolution::Decl(id);
        }
    }
    let mut globals = same_name.iter().copied().filter(|&id| analysis.decls[id].kind == DeclKind::Global);
    match (globals.next(), globals.next()) {
        (Some(id), None) => Resolution::Decl(id),
        (Some(_), Some(_)) => Resolution::Ambiguous,
        _ => Resolution::None,
    }
}

fn resolve_function(analysis: &Analysis, name: &str) -> Resolution {
    let found: &[usize] = analysis.funcs_by_name.get(name).map_or(&[], Vec::as_slice);
    match found {
        [id] => Resolution::Decl(*id),
        [] => Resolution::None,
        _ => Resolution::Ambiguous,
    }
}

/// Whether the word at `index` can be a name reference (not a field
/// after `.`, a label after `@`/`jump`, or a state name).
fn is_ref(tokens: &[Token], index: usize) -> bool {
    if tokens[index].kind != Kind::Word || index == 0 {
        return tokens[index].kind == Kind::Word;
    }
    let prev = &tokens[index - 1];
    if prev.text == "." || prev.text == "@" {
        return false;
    }
    if prev.kind == Kind::Word && matches!(prev.text.as_str(), "jump" | "state") {
        return false;
    }
    true
}

fn is_assignment(tokens: &[Token], index: usize) -> bool {
    let next = tokens.get(index + 1).map(|t| t.text.as_str());
    let prev = tokens.get(index.wrapping_sub(1)).map(|t| t.text.as_str());
    matches!(next, Some("=" | "+=" | "-=" | "*=" | "/=" | "&=" | "|=" | "^=" | "++" | "--"))
        // The lexer splits `%=`, so it arrives as two tokens.
        || (next == Some("%") && tokens.get(index + 2).is_some_and(|t| t.text == "="))
        || matches!(prev, Some("++" | "--"))
}

fn int_value(text: &str) -> Option<i64> {
    let text = text.strip_suffix(['u', 'U', 'l', 'L']).unwrap_or(text);
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        // LSL integers are signed 32-bit: 0xffffffff is -1.
        u32::from_str_radix(hex, 16).ok().map(|v| v as i32 as i64)
    } else if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

fn is_int_token(token: &Token) -> bool {
    token.kind == Kind::Number && int_value(&token.text).is_some()
}

fn is_float_token(token: &Token) -> bool {
    token.kind == Kind::Number && int_value(&token.text).is_none() && token.text.parse::<f64>().is_ok()
}

/// Components of a `<...>` literal over the token slice, `None` when
/// the shape is not a plain numeric literal.
fn vector_components(tokens: &[Token]) -> Option<Vec<f64>> {
    if tokens.len() < 3 || tokens[0].text != "<" || tokens[tokens.len() - 1].text != ">" {
        return None;
    }
    let mut values = Vec::new();
    let mut expect_value = true;
    for token in &tokens[1..tokens.len() - 1] {
        if expect_value {
            if token.kind != Kind::Number {
                return None;
            }
            values.push(token.text.parse::<f64>().ok()?);
            expect_value = false;
        } else if token.text == "," {
            expect_value = true;
        } else {
            return None;
        }
    }
    (!expect_value).then_some(values)
}

fn is_default_literal(ty: &str, tokens: &[Token]) -> bool {
    match ty {
        "integer" | "float" => tokens.len() == 1 && tokens[0].kind == Kind::Number && tokens[0].text.parse::<f64>().is_ok_and(|v| v == 0.0),
        "string" | "key" => tokens.len() == 1 && tokens[0].kind == Kind::String && tokens[0].text.len() == 2,
        "vector" => vector_components(tokens).is_some_and(|v| v == [0.0, 0.0, 0.0]),
        "rotation" | "quaternion" => vector_components(tokens).is_some_and(|v| v == [0.0, 0.0, 0.0, 1.0]),
        "list" => tokens.len() == 2 && tokens[0].text == "[" && tokens[1].text == "]",
        _ => false,
    }
}

/// Remove explicit initializers that restate the type's default value,
/// for globals and locals alike.
pub(super) fn remove_defaults(source: &str) -> String {
    let tokens = lex::code(source);
    let Some(analysis) = parse(&tokens) else {
        return source.to_owned();
    };
    let mut edits = Vec::new();
    for decl in &analysis.decls {
        if !matches!(decl.kind, DeclKind::Global | DeclKind::Local) {
            continue;
        }
        let Some(init) = &decl.init else { continue };
        if is_default_literal(&decl.ty, &tokens[init.first..init.last]) {
            let start = span_start_trimmed(source, tokens[init.eq_tok].start);
            edits.push((start, tokens[init.last - 1].end, String::new()));
        }
    }
    apply_edits(source, edits).unwrap_or_else(|| source.to_owned())
}

/// Return types of a few builtins whose result is certain, for cast
/// removal. Anything not listed is treated as unknown.
fn builtin_ret(name: &str) -> Option<&'static str> {
    Some(match name {
        "llGetPos" | "llGetAgentSize" => "vector",
        "llGetRot" | "llList2Rot" => "rotation",
        "llGetOwner" | "llGetOwnerKey" | "llList2Key" => "key",
        "llGetName" | "llGetObjectName" | "llList2String" | "llGetTimestamp" => "string",
        "llGetUnixTime" | "llGetListLength" | "llGetNumberOfPrims" | "llList2Integer" => "integer",
        "llGetTimeOfDay" | "llList2Float" => "float",
        "llList2Vector" => "vector",
        "llList2List" => "list",
        _ => return None,
    })
}

fn type_equiv(a: &str, b: &str) -> bool {
    a == b || matches!((a, b), ("rotation", "quaternion") | ("quaternion", "rotation"))
}

/// Parse the operand of a cast starting at `start`: its end token
/// index (exclusive) and its type when provable.
fn cast_operand(tokens: &[Token], start: usize, analysis: &Analysis, depth: usize) -> Option<(usize, Option<String>)> {
    if depth > 64 {
        return None;
    }
    let token = tokens.get(start)?;
    match token.kind {
        Kind::Number => Some((start + 1, Some(if is_int_token(token) { "integer" } else { "float" }.to_owned()))),
        Kind::String => Some((start + 1, Some("string".to_owned()))),
        Kind::Symbol if token.text == "<" => {
            let mut end = start + 1;
            let mut commas = 0usize;
            let mut clean = true;
            while end < tokens.len() && tokens[end].text != ">" {
                match tokens[end].text.as_str() {
                    "," => commas += 1,
                    "-" | "+" => {}
                    t if tokens[end].kind == Kind::Number => {
                        let _ = t;
                    }
                    _ => clean = false,
                }
                end += 1;
            }
            if end >= tokens.len() {
                return None;
            }
            let ty = if clean {
                match commas {
                    2 => Some("vector".to_owned()),
                    3 => Some("rotation".to_owned()),
                    _ => None,
                }
            } else {
                None
            };
            Some((end + 1, ty))
        }
        Kind::Symbol if token.text == "[" => {
            let close = *analysis.bracket_match.get(&start)?;
            Some((close + 1, Some("list".to_owned())))
        }
        Kind::Symbol if token.text == "(" => {
            if is_type(tokens.get(start + 1).map(|t| t.text.as_str()).unwrap_or_default())
                && tokens.get(start + 2).is_some_and(|t| t.text == ")")
            {
                let cast_ty = tokens[start + 1].text.clone();
                let (end, _) = cast_operand(tokens, start + 3, analysis, depth + 1)?;
                Some((end, Some(cast_ty)))
            } else {
                let close = *analysis.paren_match.get(&start)?;
                let inner = cast_operand(tokens, start + 1, analysis, depth + 1);
                let ty = inner.and_then(|(end, ty)| (end == close).then_some(ty)).flatten();
                Some((close + 1, ty))
            }
        }
        Kind::Word => {
            let mut end = start + 1;
            let mut ty: Option<String> = if tokens.get(end).is_some_and(|t| t.text == "(") {
                if let Resolution::Decl(body_id) = resolve_function(analysis, &token.text) {
                    analysis.bodies[body_id].ret_ty.clone().or_else(|| Some("void".to_owned()))
                } else if let Resolution::None = resolve_function(analysis, &token.text) {
                    builtin_ret(&token.text).map(str::to_owned)
                } else {
                    None
                }
            } else {
                match resolve_var(analysis, start, &token.text) {
                    Resolution::Decl(id) => Some(analysis.decls[id].ty.clone()),
                    _ => None,
                }
            };
            // Consume the call itself before the postfix loop, whose
            // `(` arm is for a call on the result.
            if tokens.get(end).is_some_and(|t| t.text == "(") {
                let close = *analysis.paren_match.get(&end)?;
                end = close + 1;
            }
            loop {
                match tokens.get(end).map(|t| t.text.as_str()) {
                    Some("(") => {
                        let close = *analysis.paren_match.get(&end)?;
                        ty = None;
                        end = close + 1;
                    }
                    Some("[") => {
                        let close = *analysis.bracket_match.get(&end)?;
                        ty = Some("list".to_owned());
                        end = close + 1;
                    }
                    Some(".") if tokens.get(end + 1).is_some_and(|t| t.kind == Kind::Word) => {
                        ty = match ty.as_deref() {
                            Some("vector") => Some("float".to_owned()),
                            _ => None,
                        };
                        end += 2;
                    }
                    _ => break,
                }
            }
            Some((end, ty))
        }
        _ => None,
    }
}

/// Remove casts whose operand already has the cast's type.
pub(super) fn remove_casts(source: &str) -> String {
    let tokens = lex::code(source);
    let Some(analysis) = parse(&tokens) else {
        return source.to_owned();
    };
    let mut edits = Vec::new();
    for i in 0..tokens.len() {
        if tokens[i].text != "("
            || !tokens.get(i + 1).is_some_and(|t| is_type(&t.text))
            || !tokens.get(i + 2).is_some_and(|t| t.text == ")")
        {
            continue;
        }
        if let Some((_, Some(ty))) = cast_operand(&tokens, i + 3, &analysis, 0)
            && type_equiv(&tokens[i + 1].text, &ty)
        {
            edits.push((tokens[i].start, tokens[i + 2].end, String::new()));
        }
    }
    apply_edits(source, edits).unwrap_or_else(|| source.to_owned())
}

fn signed_number(tokens: &[Token]) -> Option<f64> {
    match tokens.len() {
        1 if tokens[0].kind == Kind::Number => tokens[0].text.parse().ok(),
        2 if matches!(tokens[0].text.as_str(), "-" | "+") && tokens[1].kind == Kind::Number => {
            let value: f64 = tokens[1].text.parse().ok()?;
            Some(if tokens[0].text == "-" { -value } else { value })
        }
        _ => None,
    }
}

fn is_literal_for(ty: &str, tokens: &[Token]) -> bool {
    match ty {
        "integer" => {
            matches!(tokens.len(), 1 | 2)
                && tokens.last().is_some_and(is_int_token)
                && tokens
                    .first()
                    .is_some_and(|t| t.kind == Kind::Number || matches!(t.text.as_str(), "-" | "+"))
        }
        "float" => {
            matches!(tokens.len(), 1 | 2)
                && tokens.last().is_some_and(is_float_token)
                && tokens
                    .first()
                    .is_some_and(|t| t.kind == Kind::Number || matches!(t.text.as_str(), "-" | "+"))
        }
        // A key's literal is a string token: substituting it into a
        // list would change the entry from key to string, which
        // llGetListEntryType can tell apart. Only strings propagate.
        "string" => tokens.len() == 1 && tokens[0].kind == Kind::String,
        "key" => false,
        "vector" | "rotation" | "quaternion" => {
            let Some(parts) = vector_parts(tokens) else { return false };
            let wanted = if ty == "vector" { 3 } else { 4 };
            parts.len() == wanted && parts.iter().all(|p| signed_number(p).is_some())
        }
        "list" => is_list_literal(tokens, 0),
        _ => false,
    }
}

/// Component token slices of a `<...>` literal.
fn vector_parts(tokens: &[Token]) -> Option<Vec<&[Token]>> {
    if tokens.len() < 3 || tokens[0].text != "<" || tokens[tokens.len() - 1].text != ">" {
        return None;
    }
    let mut parts = Vec::new();
    let mut at = 1usize;
    for i in 1..tokens.len() - 1 {
        if tokens[i].text == "," && !matches!(tokens[i - 1].text.as_str(), "," | "<") {
            parts.push(&tokens[at..i]);
            at = i + 1;
        }
    }
    parts.push(&tokens[at..tokens.len() - 1]);
    Some(parts)
}

fn is_list_literal(tokens: &[Token], depth: usize) -> bool {
    // A depth budget, like `classify_arg`'s: nested list initializers
    // must not recurse without bound on the worker stack.
    if depth > 32 || tokens.len() < 2 || tokens[0].text != "[" || tokens[tokens.len() - 1].text != "]" {
        return false;
    }
    if tokens.len() == 2 {
        return true;
    }
    split_commas(tokens, 1, tokens.len() - 1)
        .iter()
        .all(|(start, end)| is_any_literal(&tokens[*start..*end], depth + 1))
}

fn is_any_literal(tokens: &[Token], depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    if signed_number(tokens).is_some() {
        return true;
    }
    if tokens.len() == 1 && tokens[0].kind == Kind::String {
        return true;
    }
    if let Some(parts) = vector_parts(tokens) {
        return (parts.len() == 3 || parts.len() == 4) && parts.iter().all(|part| signed_number(part).is_some());
    }
    is_list_literal(tokens, depth)
}

fn default_text(ty: &str) -> &'static str {
    match ty {
        "integer" => "0",
        "float" => "0.0",
        "string" | "key" => "\"\"",
        "vector" => "<0,0,0>",
        "rotation" | "quaternion" => "<0,0,0,1>",
        _ => "[]",
    }
}

/// Whether the reference at `reference` is followed by a postfix
/// chain (`.field`, `[index]`) that ends in an assignment:
/// `axis.x = 9.0`, `items[0] += 1`. Such a write mutates the value,
/// so no plain read of it may be replaced by the initializer either.
fn postfix_assignment(tokens: &[Token], analysis: &Analysis, reference: usize) -> bool {
    let mut at = reference + 1;
    loop {
        match tokens.get(at).map(|t| t.text.as_str()) {
            Some(".") if tokens.get(at + 1).is_some_and(|t| t.kind == Kind::Word) => at += 2,
            Some("[") => match analysis.bracket_match.get(&at) {
                Some(close) => at = close + 1,
                None => return false,
            },
            _ => break,
        }
    }
    at > reference + 1
        && (tokens
            .get(at)
            .is_some_and(|t| matches!(t.text.as_str(), "=" | "+=" | "-=" | "*=" | "/=" | "&=" | "|=" | "^=" | "++" | "--"))
            // The lexer splits `%=`, so it arrives as two tokens.
            || (tokens.get(at).is_some_and(|t| t.text == "%") && tokens.get(at + 1).is_some_and(|t| t.text == "=")))
}

/// Replace references to globals that are never reassigned by their
/// literal value, and drop a declaration once nothing references it.
/// A reference that cannot take a literal safely (followed by `.` or
/// `[`) is left, and keeps its declaration alive.
#[cfg(test)]
pub(super) fn const_globals(source: &str) -> String {
    const_globals_by(source, None)
}

pub(super) fn const_globals_by(source: &str, deadline: Option<Instant>) -> String {
    let mut current = source.to_owned();
    for _ in 0..64 {
        if past_deadline(deadline) {
            return current;
        }
        let tokens = lex::code(&current);
        let Some(analysis) = parse(&tokens) else { break };
        let mut edits: Vec<Edit> = Vec::new();
        // Estimated output size, checked before each replacement copy:
        // apply_edits' own limit is too late when one long literal is
        // cloned per reference (thousands of copies of a 32 KiB string).
        let mut expanded = current.len();
        for (id, decl) in analysis.decls.iter().enumerate() {
            if past_deadline(deadline) {
                return current;
            }
            if decl.kind != DeclKind::Global || decl.multi {
                continue;
            }
            let literal: String = if let Some(init) = &decl.init {
                if !is_literal_for(&decl.ty, &tokens[init.first..init.last]) {
                    continue;
                }
                let text = &current[tokens[init.first].start..tokens[init.last - 1].end];
                if text.contains('\u{1}') {
                    continue;
                }
                text.to_owned()
            } else {
                // An unset key's default is NULL_KEY, not the empty
                // string `default_text` would substitute: in a list it
                // would change the entry's type from key to string.
                if decl.ty == "key" {
                    continue;
                }
                default_text(&decl.ty).to_owned()
            };
            let mut mine: Vec<Edit> = Vec::new();
            let mut remaining = false;
            let mut eligible = true;
            for (index, token) in tokens.iter().enumerate() {
                if token.kind != Kind::Word
                    || token.text != decl.name
                    || index == decl.name_tok
                    || !is_ref(&tokens, index)
                    || resolve_var(&analysis, index, &decl.name) != Resolution::Decl(id)
                {
                    continue;
                }
                if tokens.get(index + 1).is_some_and(|t| t.text == "(") {
                    continue;
                }
                if is_assignment(&tokens, index)
                    || postfix_assignment(&tokens, &analysis, index)
                    || decl.init.as_ref().is_some_and(|init| init.first <= index && index < init.last)
                {
                    eligible = false;
                    break;
                }
                if tokens.get(index + 1).is_some_and(|t| matches!(t.text.as_str(), "." | "[")) {
                    remaining = true;
                    continue;
                }
                let grown = expanded + literal.len().saturating_sub(token.end - token.start);
                if grown > aurora_net::scripts::MAX_SOURCE {
                    return current;
                }
                expanded = grown;
                mine.push((token.start, token.end, literal.clone()));
            }
            if !eligible {
                continue;
            }
            if !remaining {
                mine.push((tokens[decl.stmt_start_tok].start, tokens[decl.stmt_end_tok].end, String::new()));
            }
            edits.extend(mine);
        }
        if edits.is_empty() {
            break;
        }
        match apply_edits(&current, edits) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}

struct ArgInfo {
    literal_only: bool,
    vars: Vec<String>,
    /// The argument's proven type, when its form establishes one
    /// (a literal, a cast, a vector or list literal). A bare
    /// identifier's type is resolved at the call site instead.
    ty: Option<String>,
}

/// Whether the argument is a primary that member or index access can
/// safely bind to after substitution: a single token, a signed
/// number, or a fully parenthesized form.
fn arg_is_simple_primary(tokens: &[Token], start: usize, end: usize) -> bool {
    let (mut s, mut e) = (start, end);
    while e - s >= 2 && tokens[s].text == "(" && lex::close(tokens, s, "(", ")") == Some(e - 1) {
        s += 1;
        e -= 1;
    }
    e - s == 1 || (e - s == 2 && matches!(tokens[s].text.as_str(), "-" | "+") && tokens[s + 1].kind == Kind::Number)
}

fn classify_arg(tokens: &[Token], start: usize, end: usize, depth: usize) -> Option<ArgInfo> {
    if depth > 32 || start >= end {
        return None;
    }
    let slice = &tokens[start..end];
    // A cast wraps only the operand after it, not the whole argument.
    if end - start >= 4 && slice[0].text == "(" && is_type(&slice[1].text) && slice[2].text == ")" {
        let cast_ty = slice[1].text.clone();
        let mut inner = classify_arg(tokens, start + 3, end, depth + 1)?;
        inner.ty = Some(cast_ty);
        return Some(inner);
    }
    if slice[0].text == "(" && slice[slice.len() - 1].text == ")" && lex::close(tokens, start, "(", ")") == Some(end - 1) {
        return classify_arg(tokens, start + 1, end - 1, depth + 1);
    }
    if end - start == 1 {
        let token = &tokens[start];
        return match token.kind {
            Kind::Number | Kind::String => Some(ArgInfo {
                literal_only: true,
                vars: Vec::new(),
                ty: Some(
                    if token.kind == Kind::String {
                        "string"
                    } else if is_int_token(token) {
                        "integer"
                    } else {
                        "float"
                    }
                    .to_owned(),
                ),
            }),
            Kind::Word if is_ref(tokens, start) => Some(ArgInfo {
                literal_only: false,
                vars: vec![token.text.clone()],
                ty: None,
            }),
            _ => None,
        };
    }
    if end - start == 2 && matches!(tokens[start].text.as_str(), "-" | "+") && tokens[start + 1].kind == Kind::Number {
        return Some(ArgInfo {
            literal_only: true,
            vars: Vec::new(),
            ty: Some(if is_int_token(&tokens[start + 1]) { "integer" } else { "float" }.to_owned()),
        });
    }
    if slice[0].text == "<" && slice[slice.len() - 1].text == ">" || slice[0].text == "[" && slice[slice.len() - 1].text == "]" {
        let inner = (start + 1, end - 1);
        let mut info = ArgInfo {
            literal_only: true,
            vars: Vec::new(),
            ty: Some(if slice[0].text == "<" { "vector" } else { "list" }.to_owned()),
        };
        if inner.0 < inner.1 {
            for (part_start, part_end) in split_commas(tokens, inner.0, inner.1).into_iter().filter(|(s, e)| s < e) {
                let part = classify_arg(tokens, part_start, part_end, depth + 1)?;
                info.literal_only &= part.literal_only;
                info.vars.extend(part.vars);
            }
        }
        return Some(info);
    }
    None
}

/// The name token of the innermost call enclosing `index`, found by
/// walking back to its unmatched `(` (the distance is the call's own
/// span, not the whole script's paren map).
fn enclosing_call_name(tokens: &[Token], index: usize) -> Option<usize> {
    let mut depth = 0usize;
    for j in (0..index).rev() {
        match tokens[j].text.as_str() {
            ")" => depth += 1,
            "(" => {
                if depth == 0 {
                    return (j > 0).then_some(j - 1);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Inline eligible void helpers: called exactly once, as a whole
/// statement, with no `return`/`state`/label in the body, purely
/// readable arguments, and parameters that are never assigned.
/// Independent helpers (neither calls the other, neither call site
/// lies in the other's body, spans disjoint) are batched per parse;
/// the rest wait for the next re-analysis.
#[cfg(test)]
pub(super) fn inline_helpers(source: &str) -> String {
    inline_helpers_by(source, None)
}

pub(super) fn inline_helpers_by(source: &str, deadline: Option<Instant>) -> String {
    let mut current = source.to_owned();
    for _ in 0..256 {
        if past_deadline(deadline) {
            return current;
        }
        let tokens = lex::code(&current);
        let Some(analysis) = parse(&tokens) else { break };
        let batches = find_inlines(&current, &tokens, &analysis);
        if batches.is_empty() {
            break;
        }
        let edits: Vec<Edit> = batches.into_iter().flatten().collect();
        match apply_edits(&current, edits) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}

fn body_calls_name(tokens: &[Token], body: &Body, name: &str) -> bool {
    (body.open + 1..body.close)
        .any(|index| tokens[index].kind == Kind::Word && tokens[index].text == name && tokens.get(index + 1).is_some_and(|t| t.text == "("))
}

fn find_inlines(source: &str, tokens: &[Token], analysis: &Analysis) -> Vec<Vec<Edit>> {
    let mut candidates: Vec<(usize, usize, Vec<Edit>)> = Vec::new();
    for (body_id, body) in analysis.bodies.iter().enumerate() {
        if body.is_event || body.ret_ty.is_some() {
            continue;
        }
        let Some(name) = body.name.as_ref() else { continue };
        let mut calls = Vec::new();
        let mut other_ref = false;
        for (index, token) in tokens.iter().enumerate() {
            if token.kind != Kind::Word || token.text != *name || !is_ref(tokens, index) || body.name_tok == Some(index) {
                continue;
            }
            if tokens.get(index + 1).is_some_and(|t| t.text == "(")
                && resolve_function(analysis, name) == Resolution::Decl(body_id)
                && resolve_var(analysis, index, name) == Resolution::None
            {
                calls.push(index);
            } else {
                other_ref = true;
            }
        }
        if other_ref || calls.len() != 1 {
            continue;
        }
        let call = calls[0];
        if body.open < call && call < body.close {
            continue;
        }
        let args_open = call + 1;
        let Some(args_close) = analysis.paren_match.get(&args_open).copied() else {
            continue;
        };
        if !tokens.get(args_close + 1).is_some_and(|t| t.text == ";") {
            continue;
        }
        let prev_ok = call == 0
            || matches!(tokens[call - 1].text.as_str(), ";" | "{" | "}" | ")" | ":")
            || (tokens[call - 1].kind == Kind::Word && matches!(tokens[call - 1].text.as_str(), "else" | "do"));
        if !prev_ok {
            continue;
        }
        let args: Vec<(usize, usize)> = if args_open + 1 == args_close {
            Vec::new()
        } else {
            split_commas(tokens, args_open + 1, args_close)
        };
        if args.len() != body.params.len() {
            continue;
        }
        // Body rules: straight-line transplant only.
        let mut disqualified = false;
        for token in tokens.iter().take(body.close).skip(body.open + 1) {
            if (token.kind == Kind::Word && matches!(token.text.as_str(), "return" | "state" | "jump" | "switch")) || token.text == "@" {
                disqualified = true;
                break;
            }
        }
        if disqualified {
            continue;
        }
        let Some(caller) = containing_body(analysis, call) else {
            continue;
        };
        let caller_active: HashSet<&str> = analysis
            .decls
            .iter()
            .filter(|d| {
                d.func == Some(caller) && matches!(d.kind, DeclKind::Param | DeclKind::Local) && d.name_tok <= call && call < d.scope_end
            })
            .map(|d| d.name.as_str())
            .collect();
        // Free references in the body must not be captured by a
        // caller local or parameter at the call site.
        for index in body.open + 1..body.close {
            let token = &tokens[index];
            if token.kind != Kind::Word || !is_ref(tokens, index) {
                continue;
            }
            if tokens.get(index + 1).is_some_and(|t| t.text == "(") {
                if matches!(resolve_function(analysis, &token.text), Resolution::Decl(_)) && caller_active.contains(token.text.as_str()) {
                    disqualified = true;
                    break;
                }
            } else if let Resolution::Decl(id) = resolve_var(analysis, index, &token.text)
                && analysis.decls[id].kind == DeclKind::Global
                && caller_active.contains(token.text.as_str())
            {
                disqualified = true;
                break;
            }
        }
        if disqualified {
            continue;
        }
        let mut body_edits: Vec<Edit> = Vec::new();
        let body_start = tokens[body.open].end;
        // Estimated substituted body size, checked before each argument
        // copy (see const_globals_by): apply_edits' limit alone would
        // let one long argument be cloned per reference unboundedly.
        let mut substituted_len = tokens[body.close].start - body_start;
        // Loop spans in this body (for/while/do statements), for
        // the loop-carried write check below.
        let loop_spans: Vec<(usize, usize)> = (body.open + 1..body.close)
            .filter(|index| tokens[*index].kind == Kind::Word && matches!(tokens[*index].text.as_str(), "for" | "while" | "do"))
            .map(|index| {
                let end = statement_end(tokens, index, &analysis.brace_match, &analysis.paren_match, 0).unwrap_or(body.close);
                (index, end)
            })
            .collect();
        for (param_pos, param_id) in body.params.iter().enumerate() {
            let param = &analysis.decls[*param_id];
            let (arg_start, arg_end) = args[param_pos];
            let Some(arg) = classify_arg(tokens, arg_start, arg_end, 0) else {
                disqualified = true;
                break;
            };
            let arg_text = &source[tokens[arg_start].start..tokens[arg_end - 1].end];
            let mut refs = Vec::new();
            for index in body.open + 1..body.close {
                let token = &tokens[index];
                if token.kind == Kind::Word
                    && token.text == param.name
                    && is_ref(tokens, index)
                    && resolve_var(analysis, index, &param.name) == Resolution::Decl(*param_id)
                {
                    // A write through a component or index (`p.x = …`,
                    // `p[0] = …`) mutates the substituted argument
                    // variable, where the parameter was the callee's copy.
                    if is_assignment(tokens, index) || postfix_assignment(tokens, analysis, index) {
                        disqualified = true;
                        break;
                    }
                    refs.push(index);
                }
            }
            if disqualified {
                break;
            }
            if refs.len() > 1 && !arg.literal_only {
                disqualified = true;
                break;
            }
            // The argument's proven type must match the parameter's
            // exactly: an int passed as a float prints differently
            // under a `(string)` cast inside the body.
            if !refs.is_empty() {
                let proven = arg.ty.clone().or_else(|| {
                    let (mut s, mut e) = (arg_start, arg_end);
                    while e - s >= 2 && tokens[s].text == "(" && lex::close(tokens, s, "(", ")") == Some(e - 1) {
                        s += 1;
                        e -= 1;
                    }
                    if e - s == 1 && tokens[s].kind == Kind::Word {
                        match resolve_var(analysis, call, &tokens[s].text) {
                            Resolution::Decl(id) => Some(analysis.decls[id].ty.clone()),
                            _ => None,
                        }
                    } else {
                        None
                    }
                });
                if proven.as_deref() != Some(param.ty.as_str()) {
                    disqualified = true;
                    break;
                }
            }
            for reference in &refs {
                for var in &arg.vars {
                    // The inserted name must not be captured by a
                    // local of the body around the use.
                    if let Resolution::Decl(id) = resolve_var(analysis, *reference, var)
                        && analysis.decls[id].kind == DeclKind::Local
                    {
                        disqualified = true;
                    }
                    // LSL evaluates binary operands right to left, so
                    // a write or call *after* the use within the same
                    // statement still runs before the substituted
                    // read: scan to the statement's end, not only to
                    // the use.
                    let mut stmt_start = *reference;
                    while stmt_start > body.open + 1 && !matches!(tokens[stmt_start - 1].text.as_str(), ";" | "{" | "}") {
                        stmt_start -= 1;
                    }
                    let stmt_end = statement_semi(tokens, stmt_start).unwrap_or(body.close);
                    // An assignment to the argument variable at or
                    // before the use would change what the inlined
                    // read sees; a component or index write counts
                    // too, for the same reason as on the parameter
                    // itself above.
                    for index in body.open + 1..stmt_end {
                        if tokens[index].kind == Kind::Word
                            && tokens[index].text == *var
                            && (is_assignment(tokens, index) || postfix_assignment(tokens, analysis, index))
                        {
                            disqualified = true;
                        }
                    }
                    // A call in the same statement could change a
                    // global argument variable before the substituted
                    // read (the enclosing call itself, whose argument
                    // is being filled, does not count); calls in
                    // earlier statements count as before.
                    if let Resolution::Decl(id) = resolve_var(analysis, call, var)
                        && analysis.decls[id].kind == DeclKind::Global
                    {
                        let enclosing = enclosing_call_name(tokens, *reference);
                        for index in body.open + 1..stmt_end {
                            if index != enclosing.unwrap_or(usize::MAX)
                                && tokens[index].kind == Kind::Word
                                && tokens.get(index + 1).is_some_and(|t| t.text == "(")
                                && is_ref(tokens, index)
                            {
                                disqualified = true;
                            }
                        }
                    }
                    // A read inside a loop whose body writes the
                    // argument variable — directly or through a call
                    // that may write a global — sees later iterations'
                    // writes, not the snapshot taken at the call.
                    let in_loop = loop_spans.iter().filter(|(start, end)| *start <= *reference && *reference < *end);
                    let loop_writes_var = (body.open + 1..body.close).any(|index| {
                        tokens[index].kind == Kind::Word
                            && tokens[index].text == *var
                            && (is_assignment(tokens, index) || postfix_assignment(tokens, analysis, index))
                    });
                    let loop_calls = matches!(resolve_var(analysis, call, var), Resolution::Decl(id) if analysis.decls[id].kind == DeclKind::Global)
                        && in_loop.clone().any(|(start, end)| {
                            (*start..*end).any(|index| {
                                tokens[index].kind == Kind::Word
                                    && tokens.get(index + 1).is_some_and(|t| t.text == "(")
                                    && is_ref(tokens, index)
                            })
                        });
                    if in_loop.count() > 0 && (loop_writes_var || loop_calls) {
                        disqualified = true;
                    }
                }
                if disqualified {
                    break;
                }
                // Member or index access on the parameter binds to
                // the substituted argument only when that argument
                // is a simple primary (`(vector)vec.x` would cast
                // the component instead).
                if tokens.get(reference + 1).is_some_and(|t| matches!(t.text.as_str(), "." | "["))
                    && !arg_is_simple_primary(tokens, arg_start, arg_end)
                {
                    disqualified = true;
                    break;
                }
                // A cast directly on the parameter
                // (`(integer)p`) wraps the substituted argument:
                // adjacent casts are invalid LSL, `(integer)(string)k`
                // is not, and the extra parens are harmless elsewhere.
                let cast_wrapped = *reference >= 3
                    && tokens[*reference - 1].text == ")"
                    && is_type(&tokens[*reference - 2].text)
                    && tokens[*reference - 3].text == "(";
                substituted_len +=
                    (arg_text.len() + usize::from(cast_wrapped) * 2).saturating_sub(tokens[*reference].end - tokens[*reference].start);
                if substituted_len > aurora_net::scripts::MAX_SOURCE {
                    disqualified = true;
                    break;
                }
                body_edits.push((
                    tokens[*reference].start - body_start,
                    tokens[*reference].end - body_start,
                    if cast_wrapped {
                        format!("({arg_text})")
                    } else {
                        arg_text.to_owned()
                    },
                ));
            }
            if disqualified {
                break;
            }
        }
        if disqualified {
            continue;
        }
        let body_text = &source[body_start..tokens[body.close].start];
        let Some(substituted) = apply_edits(body_text, body_edits) else {
            continue;
        };
        let block = format!("{{\n{substituted}\n}}");
        candidates.push((
            body_id,
            call,
            vec![
                (tokens[call].start, tokens[args_close + 1].end, block),
                (tokens[body.start_tok].start, tokens[body.close].end, String::new()),
            ],
        ));
    }
    let mut accepted: Vec<(usize, usize, Vec<Edit>)> = Vec::new();
    for (body_id, call, edits) in candidates {
        if accepted.len() >= 128 {
            break;
        }
        let body = &analysis.bodies[body_id];
        let independent = accepted.iter().all(|(other_id, other_call, other_edits)| {
            let other = &analysis.bodies[*other_id];
            let disjoint = edits.iter().all(|edit| other_edits.iter().all(|o| edit.1 <= o.0 || edit.0 >= o.1));
            let calls_outside = !(other.open < call && call < other.close) && !(body.open < *other_call && *other_call < body.close);
            let no_cross_calls = !body_calls_name(tokens, body, other.name.as_deref().unwrap_or_default())
                && !body_calls_name(tokens, other, body.name.as_deref().unwrap_or_default());
            disjoint && calls_outside && no_cross_calls
        });
        if independent {
            accepted.push((body_id, call, edits));
        }
    }
    accepted.into_iter().map(|(_, _, edits)| edits).collect()
}

struct NameSupply {
    counter: usize,
    pending: Option<String>,
}

impl NameSupply {
    fn candidate(counter: usize) -> String {
        let mut n = counter;
        let mut len = 1usize;
        loop {
            let total = 26usize.pow(len as u32);
            if n < total {
                let mut text = vec!['a'; len];
                let mut value = n;
                for slot in text.iter_mut().rev() {
                    *slot = char::from(b'a' + (value % 26) as u8);
                    value /= 26;
                }
                return text.into_iter().collect();
            }
            n -= total;
            len += 1;
        }
    }

    fn next(&mut self, forbidden: &HashSet<String>) -> String {
        if let Some(pending) = self.pending.take() {
            return pending;
        }
        loop {
            let candidate = Self::candidate(self.counter);
            self.counter += 1;
            if !forbidden.contains(&candidate) {
                return candidate;
            }
        }
    }

    fn push_back(&mut self, name: String) {
        self.pending = Some(name);
    }
}

/// Shorten user-defined names (globals, functions, parameters and
/// locals) to fresh one- and two-letter names that occur nowhere in
/// the source. Resolution is scope based: a shadowed reference keeps
/// referring to its own declaration, event and state names are never
/// renamed, and a name with an ambiguous reference is left whole.
pub(super) fn short_names(source: &str) -> String {
    let tokens = lex::code(source);
    let Some(analysis) = parse(&tokens) else {
        return source.to_owned();
    };
    let decl_name_toks: HashSet<usize> = analysis.decls.iter().map(|d| d.name_tok).collect();
    let body_name_toks: HashSet<usize> = analysis.bodies.iter().filter_map(|b| b.name_tok).collect();
    let mut poisoned: HashSet<String> = analysis.event_names.clone();
    poisoned.extend(analysis.state_names.iter().cloned());
    for decl in &analysis.decls {
        if decl.ambiguous {
            poisoned.insert(decl.name.clone());
        }
    }
    let var_names: HashSet<&str> = analysis
        .decls
        .iter()
        .filter(|d| d.kind == DeclKind::Global)
        .map(|d| d.name.as_str())
        .collect();
    for body in analysis.bodies.iter().filter(|b| !b.is_event) {
        if let Some(name) = &body.name
            && var_names.contains(name.as_str())
        {
            poisoned.insert(name.clone());
        }
    }
    let mut var_refs: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut func_refs: HashMap<usize, Vec<usize>> = HashMap::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != Kind::Word || decl_name_toks.contains(&index) || body_name_toks.contains(&index) || !is_ref(&tokens, index) {
            continue;
        }
        if tokens.get(index + 1).is_some_and(|t| t.text == "(") {
            match resolve_function(&analysis, &token.text) {
                Resolution::Decl(body_id) => {
                    if resolve_var(&analysis, index, &token.text) == Resolution::None {
                        func_refs.entry(body_id).or_default().push(index);
                    } else if !analysis.bodies[body_id].is_event {
                        poisoned.insert(token.text.clone());
                    }
                }
                Resolution::Ambiguous => {
                    poisoned.insert(token.text.clone());
                }
                Resolution::None => {}
            }
        } else {
            match resolve_var(&analysis, index, &token.text) {
                Resolution::Decl(id) => {
                    if analysis.decls[id].kind == DeclKind::Global && tokens.get(index + 1).is_some_and(|t| t.text == "(") {
                        poisoned.insert(token.text.clone());
                    } else {
                        var_refs.entry(id).or_default().push(index);
                    }
                }
                Resolution::Ambiguous => {
                    poisoned.insert(token.text.clone());
                }
                Resolution::None => {}
            }
        }
    }
    let mut forbidden: HashSet<String> = tokens.iter().filter(|t| t.kind == Kind::Word).map(|t| t.text.clone()).collect();
    forbidden.extend(TYPES.iter().map(|s| s.to_string()));
    forbidden.extend(KEYWORDS.iter().map(|s| s.to_string()));
    // Assign in source order, variables and functions interleaved.
    let mut order: Vec<(usize, Option<usize>, Option<usize>)> = Vec::new();
    for (id, decl) in analysis.decls.iter().enumerate() {
        order.push((decl.name_tok, Some(id), None));
    }
    for (id, body) in analysis.bodies.iter().enumerate() {
        if !body.is_event
            && let Some(name_tok) = body.name_tok
        {
            order.push((name_tok, None, Some(id)));
        }
    }
    order.sort_by_key(|entry| entry.0);
    let mut supply = NameSupply { counter: 0, pending: None };
    let mut edits: Vec<Edit> = Vec::new();
    for (_, decl_id, body_id) in order {
        let (name, name_tok, refs) = if let Some(id) = decl_id {
            (
                analysis.decls[id].name.clone(),
                analysis.decls[id].name_tok,
                var_refs.get(&id).cloned().unwrap_or_default(),
            )
        } else {
            let body = &analysis.bodies[body_id.unwrap()];
            (
                body.name.clone().unwrap_or_default(),
                body.name_tok.unwrap_or(0),
                func_refs.get(&body_id.unwrap()).cloned().unwrap_or_default(),
            )
        };
        if poisoned.contains(&name) || name.len() <= 1 {
            continue;
        }
        let fresh = supply.next(&forbidden);
        if fresh.len() >= name.len() {
            supply.push_back(fresh);
            continue;
        }
        forbidden.insert(fresh.clone());
        edits.push((tokens[name_tok].start, tokens[name_tok].end, fresh.clone()));
        for reference in refs {
            edits.push((tokens[reference].start, tokens[reference].end, fresh.clone()));
        }
    }
    apply_edits(source, edits).unwrap_or_else(|| source.to_owned())
}

// ---------------------------------------------------------------------------
// Constant evaluation, shared by the folding, builtin-folding and
// local-constant passes. An expression evaluates only when every token
// of it is a literal operation: identifiers (except TRUE/FALSE) and
// calls never evaluate, so a folded replacement cannot change when or
// whether anything else runs.

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Int(i64),
    Float(f64),
    Str(String),
    Key(String),
    Vector([f64; 3]),
    Rot([f64; 4]),
    List(Vec<Val>),
}

impl Val {
    fn numeric(&self) -> Option<f64> {
        match self {
            Val::Int(v) => Some(lsl_f32(*v as f64)),
            Val::Float(v) => Some(*v),
            _ => None,
        }
    }
}

/// LSL integers are 32-bit: a fold whose result leaves the i32 range
/// is skipped, never wrapped. The one exception is the literal
/// 2147483648 as the operand of a unary minus, handled in
/// `apply_unary`.
fn in_i32(value: i64) -> bool {
    (i32::MIN as i64..=i32::MAX as i64).contains(&value)
}

fn float_token(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 {
        return Some(if value.is_sign_negative() { "-0.0" } else { "0.0" }.to_owned());
    }
    if value.fract() == 0.0 && value.abs() <= 9.0e15 {
        return Some(format!("{value:.1}"));
    }
    let text = format!("{value}");
    if text.len() > 40 {
        return None;
    }
    // Always a float literal: never bare digits an integer context
    // could claim.
    Some(if text.contains('.') || text.contains('e') {
        text
    } else {
        format!("{text}.0")
    })
}

/// LSL floats are binary32: every folded float is rounded through
/// f32, so a fold agrees with the simulator's own arithmetic
/// (`(16777216.0 + 1.0) - 16777216.0` is 0.0 there, not 1.0).
fn lsl_f32(value: f64) -> f64 {
    value as f32 as f64
}

fn emit_val(value: &Val) -> Option<String> {
    Some(match value {
        Val::Int(v) if in_i32(*v) => v.to_string(),
        Val::Int(_) => return None,
        Val::Float(v) => float_token(*v)?,
        Val::Str(s) => lex::quoted(s),
        // A key in a list is not a string: keep the conversion so
        // the entry stays a key.
        Val::Key(s) => format!("((key){})", lex::quoted(s)),
        Val::Vector(parts) => {
            let parts: Option<Vec<_>> = parts.iter().map(|p| float_token(*p)).collect();
            format!("<{}>", parts?.join(","))
        }
        Val::Rot(parts) => {
            let parts: Option<Vec<_>> = parts.iter().map(|p| float_token(*p)).collect();
            format!("<{}>", parts?.join(","))
        }
        Val::List(items) => {
            let parts: Option<Vec<_>> = items.iter().map(emit_val).collect();
            format!("[{}]", parts?.join(","))
        }
    })
}

fn apply_binary(op: &str, left: Val, right: Val) -> Option<Val> {
    if let (Val::Int(a), Val::Int(b)) = (&left, &right)
        && (!in_i32(*a) || !in_i32(*b))
    {
        return None;
    }
    match op {
        "&&" | "||" => {
            let (Val::Int(a), Val::Int(b)) = (&left, &right) else { return None };
            Some(Val::Int(if op == "&&" { *a != 0 && *b != 0 } else { *a != 0 || *b != 0 } as i64))
        }
        "==" | "!=" => {
            let equal = match (&left, &right) {
                (Val::Int(a), Val::Int(b)) => a == b,
                (Val::Str(a), Val::Str(b)) | (Val::Key(a), Val::Key(b)) => a == b,
                (Val::Vector(a), Val::Vector(b)) => a == b,
                (Val::Rot(a), Val::Rot(b)) => a == b,
                _ => {
                    let (a, b) = (left.numeric()?, right.numeric()?);
                    a == b
                }
            };
            // LSO `!=` on strings/keys is a strcmp-style value, not the
            // boolean negation: folding an unequal pair to 1 would flip
            // branches that test its bits. Equal operands still fold.
            if op == "!=" && !equal && matches!((&left, &right), (Val::Str(_), Val::Str(_)) | (Val::Key(_), Val::Key(_))) {
                return None;
            }
            Some(Val::Int((equal == (op == "==")) as i64))
        }
        "<" | "<=" | ">" | ">=" => {
            let (a, b) = match (&left, &right) {
                (Val::Int(a), Val::Int(b)) => (*a as f64, *b as f64),
                _ => (left.numeric()?, right.numeric()?),
            };
            if !a.is_finite() || !b.is_finite() {
                return None;
            }
            Some(Val::Int(match op {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                _ => a >= b,
            } as i64))
        }
        "<<" | ">>" | "&" | "|" | "^" => {
            let (Val::Int(a), Val::Int(b)) = (left, right) else { return None };
            let value = match op {
                "<<" => a.checked_shl(u32::try_from(b).ok()?)?,
                ">>" => a.checked_shr(u32::try_from(b).ok()?)?,
                "&" => a & b,
                "|" => a | b,
                _ => a ^ b,
            };
            in_i32(value).then_some(Val::Int(value))
        }
        "+" if matches!((&left, &right), (Val::Str(_), Val::Str(_))) => {
            let (Val::Str(a), Val::Str(b)) = (left, right) else { return None };
            Some(Val::Str(format!("{a}{b}")))
        }
        "+" | "-" if matches!((&left, &right), (Val::List(_), Val::List(_))) && op == "+" => {
            let (Val::List(mut a), Val::List(b)) = (left, right) else {
                return None;
            };
            a.extend(b);
            Some(Val::List(a))
        }
        "+" | "-" if matches!((&left, &right), (Val::Vector(_), Val::Vector(_))) => {
            let (Val::Vector(a), Val::Vector(b)) = (&left, &right) else {
                return None;
            };
            let mut out = [0.0; 3];
            for i in 0..3 {
                out[i] = lsl_f32(if op == "+" { a[i] + b[i] } else { a[i] - b[i] });
                if !out[i].is_finite() {
                    return None;
                }
            }
            Some(Val::Vector(out))
        }
        "*" | "/" | "+" | "-" if left.numeric().is_some() && right.numeric().is_some() => {
            if let (Val::Int(a), Val::Int(b)) = (&left, &right) {
                let value = match op {
                    "+" => a.checked_add(*b)?,
                    "-" => a.checked_sub(*b)?,
                    "*" => a.checked_mul(*b)?,
                    "/" => a.checked_div(*b)?,
                    _ => return None,
                };
                return in_i32(value).then_some(Val::Int(value));
            }
            let (a, b) = (left.numeric()?, right.numeric()?);
            let value = match op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                _ => a / b,
            };
            let value = lsl_f32(value);
            value.is_finite().then_some(Val::Float(value))
        }
        "*" | "/" => {
            let (vector, scalar) = match (&left, &right) {
                (Val::Vector(v), s) => (*v, s.numeric()?),
                (s, Val::Vector(v)) if op == "*" => (*v, s.numeric()?),
                _ => return None,
            };
            let mut out = [0.0; 3];
            for i in 0..3 {
                out[i] = lsl_f32(if op == "*" { vector[i] * scalar } else { vector[i] / scalar });
                if !out[i].is_finite() {
                    return None;
                }
            }
            Some(Val::Vector(out))
        }
        "%" => {
            let (Val::Int(a), Val::Int(b)) = (left, right) else { return None };
            Some(Val::Int(a.checked_rem(b)?))
        }
        _ => None,
    }
}

fn apply_unary(op: &str, value: Val) -> Option<Val> {
    Some(match (op, value) {
        // The one literal outside the i32 range: 2147483648 negated.
        ("-", Val::Int(2_147_483_648)) => Val::Int(i32::MIN as i64),
        // Negating i32::MIN would leave the i32 range: not folded (the
        // simulator wraps it back to i32::MIN, and numeric() would
        // otherwise compare the unwrapped value).
        ("-", Val::Int(v)) if v == i32::MIN as i64 => return None,
        ("-", Val::Int(v)) if in_i32(v) => Val::Int(-v),
        ("-", Val::Float(v)) => Val::Float(-v),
        ("+", Val::Int(v)) if in_i32(v) => Val::Int(v),
        ("+", Val::Float(v)) => Val::Float(v),
        ("-", Val::Vector(v)) => Val::Vector([-v[0], -v[1], -v[2]]),
        ("!", Val::Int(v)) if in_i32(v) => Val::Int((v == 0) as i64),
        ("~", Val::Int(v)) if in_i32(v) => Val::Int(!v),
        _ => return None,
    })
}

fn apply_cast(ty: &str, value: Val) -> Option<Val> {
    Some(match (ty, &value) {
        ("integer", Val::Int(v)) if in_i32(*v) => value,
        ("integer", Val::Float(v)) if v.is_finite() && *v >= i32::MIN as f64 && *v <= i32::MAX as f64 => Val::Int(*v as i64),
        ("float", Val::Float(_)) => value,
        ("float", Val::Int(v)) if in_i32(*v) => Val::Float(lsl_f32(*v as f64)),
        ("string", Val::Str(_)) | ("string", Val::Key(_)) => Val::Str(match value {
            Val::Str(s) | Val::Key(s) => s,
            _ => unreachable!(),
        }),
        ("string", Val::Int(v)) if in_i32(*v) => Val::Str(v.to_string()),
        ("key", Val::Key(_)) => value,
        ("key", Val::Str(s)) => Val::Key(s.clone()),
        ("vector", Val::Vector(_)) => value,
        ("rotation" | "quaternion", Val::Rot(_)) => value,
        ("list", Val::List(_)) => value,
        _ => return None,
    })
}

struct ConstParser<'a> {
    toks: &'a [Token],
    pos: usize,
    end: usize,
    depth: usize,
}

macro_rules! binary_level {
    ($name:ident, $next:ident, [$($op:literal),+ $(,)?]) => {
        fn $name(&mut self) -> Option<Val> {
            let mut lhs = self.$next()?;
            loop {
                let op = match self.peek().map(|t| t.text.as_str()) {
                    $(Some($op) => $op,)+
                    _ => break,
                };
                self.pos += 1;
                let rhs = self.$next()?;
                lhs = apply_binary(op, lhs, rhs)?;
            }
            Some(lhs)
        }
    };
}

impl<'a> ConstParser<'a> {
    fn peek(&self) -> Option<&Token> {
        (self.pos < self.end).then(|| &self.toks[self.pos])
    }

    fn eat(&mut self, text: &str) -> bool {
        if self.peek().is_some_and(|t| t.text == text) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    // LSL gives && and || the same precedence, left-associative:
    // `1 || 1 && 0` groups as `(1 || 1) && 0`.
    binary_level!(parse_logical, parse_bitor, ["||", "&&"]);
    binary_level!(parse_bitor, parse_xor, ["|"]);
    binary_level!(parse_xor, parse_bitand, ["^"]);
    binary_level!(parse_bitand, parse_equality, ["&"]);
    binary_level!(parse_equality, parse_relational, ["==", "!="]);
    binary_level!(parse_relational, parse_shift, ["<", "<=", ">", ">="]);
    binary_level!(parse_shift, parse_additive, ["<<", ">>"]);
    binary_level!(parse_additive, parse_multiplicative, ["+", "-"]);
    binary_level!(parse_multiplicative, parse_unary, ["*", "/", "%"]);

    fn parse_expr(&mut self) -> Option<Val> {
        self.parse_logical()
    }

    fn parse_unary(&mut self) -> Option<Val> {
        if self.depth > 64 {
            return None;
        }
        let op = match self.peek().map(|t| t.text.as_str()) {
            Some("-") => "-",
            Some("+") => "+",
            Some("!") => "!",
            Some("~") => "~",
            _ => return self.parse_postfix(),
        };
        self.pos += 1;
        self.depth += 1;
        let value = self.parse_unary()?;
        self.depth -= 1;
        apply_unary(op, value)
    }

    fn parse_postfix(&mut self) -> Option<Val> {
        let mut value = self.parse_primary()?;
        loop {
            match self.peek().map(|t| t.text.as_str()) {
                Some("[") => {
                    self.pos += 1;
                    let index = self.parse_expr()?;
                    if !self.eat("]") {
                        return None;
                    }
                    let (Val::List(items), Val::Int(index)) = (&value, &index) else {
                        return None;
                    };
                    value = Val::List(vec![items.get(usize::try_from(*index).ok()?)?.clone()]);
                }
                Some(".") => {
                    self.pos += 1;
                    let field = self.peek()?.text.clone();
                    self.pos += 1;
                    let Val::Vector(parts) = value else { return None };
                    value = Val::Float(match field.as_str() {
                        "x" => parts[0],
                        "y" => parts[1],
                        "z" => parts[2],
                        _ => return None,
                    });
                }
                Some("++" | "--") => return None,
                _ => break,
            }
        }
        Some(value)
    }

    fn parse_number(&mut self) -> Option<Val> {
        let first = self.toks[self.pos].text.clone();
        // An exponent sign is its own token in this lexer (`1e` `-` `3`).
        if (first.ends_with('e') || first.ends_with('E'))
            && self.pos + 2 < self.end
            && matches!(self.toks[self.pos + 1].text.as_str(), "-" | "+")
            && self.toks[self.pos + 2].kind == Kind::Number
        {
            let text = format!("{}{}{}", first, self.toks[self.pos + 1].text, self.toks[self.pos + 2].text);
            self.pos += 3;
            return text.parse::<f64>().ok().map(lsl_f32).filter(|v| v.is_finite()).map(Val::Float);
        }
        self.pos += 1;
        if let Some(v) = int_value(&first) {
            Some(Val::Int(v))
        } else {
            first.parse::<f64>().ok().map(lsl_f32).filter(|v| v.is_finite()).map(Val::Float)
        }
    }

    fn parse_primary(&mut self) -> Option<Val> {
        if self.depth > 64 {
            return None;
        }
        let token = self.peek()?.clone();
        match token.kind {
            Kind::Number => self.parse_number(),
            Kind::String => {
                self.pos += 1;
                let text = &token.text;
                if text.len() < 2 || text.contains('\\') {
                    return None;
                }
                Some(Val::Str(text[1..text.len() - 1].to_owned()))
            }
            Kind::Word => {
                self.pos += 1;
                match token.text.as_str() {
                    "TRUE" => Some(Val::Int(1)),
                    "FALSE" => Some(Val::Int(0)),
                    _ => None,
                }
            }
            Kind::Symbol if token.text == "(" => {
                self.depth += 1;
                let result = if self.toks.get(self.pos + 1).is_some_and(|t| is_type(&t.text))
                    && self.toks.get(self.pos + 2).is_some_and(|t| t.text == ")")
                {
                    let ty = self.toks[self.pos + 1].text.clone();
                    self.pos += 3;
                    self.parse_unary().and_then(|v| apply_cast(&ty, v))
                } else {
                    self.pos += 1;
                    let value = self.parse_expr();
                    if !self.eat(")") { None } else { value }
                };
                self.depth -= 1;
                result
            }
            Kind::Symbol if token.text == "<" => {
                self.pos += 1;
                let mut parts = Vec::new();
                loop {
                    let component = self.parse_unary()?;
                    parts.push(component.numeric()?);
                    if self.eat(",") {
                        continue;
                    }
                    break;
                }
                if !self.eat(">") {
                    return None;
                }
                match parts.len() {
                    3 => Some(Val::Vector([parts[0], parts[1], parts[2]])),
                    4 => Some(Val::Rot([parts[0], parts[1], parts[2], parts[3]])),
                    _ => None,
                }
            }
            Kind::Symbol if token.text == "[" => {
                self.pos += 1;
                let mut items = Vec::new();
                if !self.eat("]") {
                    loop {
                        items.push(self.parse_expr()?);
                        if self.eat(",") {
                            continue;
                        }
                        if !self.eat("]") {
                            return None;
                        }
                        break;
                    }
                }
                Some(Val::List(items))
            }
            _ => None,
        }
    }
}

fn eval_const(tokens: &[Token], start: usize, end: usize) -> Option<Val> {
    if start >= end || end > tokens.len() {
        return None;
    }
    let mut parser = ConstParser {
        toks: tokens,
        pos: start,
        end,
        depth: 0,
    };
    let value = parser.parse_expr()?;
    (parser.pos == end).then_some(value)
}

/// Whether an expression only reads: no calls, no assignments, no
/// increments, no division or remainder (a division by zero is a
/// runtime error worth keeping) and no list indexing (whose
/// empty-list error is likewise observable).
fn pure_expr(tokens: &[Token], start: usize, end: usize) -> bool {
    (start..end).all(|i| {
        let token = &tokens[i];
        !(token.kind == Kind::Word && tokens.get(i + 1).is_some_and(|t| t.text == "("))
            && !matches!(
                token.text.as_str(),
                "=" | "+=" | "-=" | "*=" | "/=" | "&=" | "|=" | "^=" | "++" | "--" | "[" | "/" | "%"
            )
    })
}

fn statement_semi(tokens: &[Token], start: usize) -> Option<usize> {
    let mut depths = Depths::default();
    for k in start..tokens.len() {
        if tokens[k].text == "}" && depths.brace == 0 {
            return None;
        }
        depths.step(tokens, k, k == start);
        if tokens[k].text == ";" && depths.all_zero() {
            return Some(k);
        }
    }
    None
}

/// Whether the token at `start` sits in a `for` header's condition
/// clause (between its two separators): `for (; n++; )`. There the
/// preceding `;` is a header separator, not a statement boundary,
/// and the expression's value decides looping, so it is never a
/// removable standalone statement. The init and update clauses
/// (before the first / after the second separator) do not count.
fn in_for_condition(tokens: &[Token], start: usize) -> bool {
    if start == 0 {
        return false;
    }
    let mut depth = 0usize;
    let mut separators = 0usize;
    let mut i = start;
    while i > 0 {
        i -= 1;
        match tokens[i].text.as_str() {
            ")" => depth += 1,
            "(" => {
                if depth == 0 {
                    return separators == 1 && i > 0 && tokens[i - 1].kind == Kind::Word && tokens[i - 1].text == "for";
                }
                depth -= 1;
            }
            ";" if depth == 0 => separators += 1,
            // A brace at this nesting ends the search: no header
            // paren enclosing `start` lies beyond the block it opens
            // or closes, which also bounds the scan by the block.
            "{" | "}" if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// What deleting the statement starting at `start` must leave
/// behind: nothing at a block boundary, an empty statement where
/// the statement was an unbraced body (`if (..) stmt;`, `else
/// stmt;`, `while (..) stmt;`, `do stmt;`). `None` outside a
/// statement position (mid-expression), where nothing may go.
fn stmt_replacement(tokens: &[Token], start: usize) -> Option<&'static str> {
    if start == 0 {
        return Some("");
    }
    match tokens[start - 1].text.as_str() {
        // A `for` condition is not a standalone statement, whatever
        // precedes it (`for (; n++; )`): keep it.
        ";" if in_for_condition(tokens, start) => None,
        ";" | "{" | "}" => Some(""),
        ")" | "else" | "do" => Some(";"),
        _ => None,
    }
}

/// The token range of a whole simple assignment statement to the local
/// whose name is at `reference`, when removing it leaves valid code,
/// and what to leave in its place. Compound division is never
/// removable: `x /= 0` traps at run time, and deleting it would
/// suppress that error.
fn removable_assignment(tokens: &[Token], reference: usize) -> Option<(usize, usize, &'static str)> {
    if matches!(tokens.get(reference.wrapping_sub(1)).map(|t| t.text.as_str()), Some("++" | "--"))
        && tokens.get(reference + 1).is_some_and(|t| t.text == ";")
    {
        let start = reference - 1;
        return stmt_replacement(tokens, start).map(|replacement| (start, reference + 1, replacement));
    }
    if matches!(tokens.get(reference + 1).map(|t| t.text.as_str()), Some("++" | "--"))
        && tokens.get(reference + 2).is_some_and(|t| t.text == ";")
    {
        return stmt_replacement(tokens, reference).map(|replacement| (reference, reference + 2, replacement));
    }
    if matches!(
        tokens.get(reference + 1).map(|t| t.text.as_str()),
        Some("=" | "+=" | "-=" | "*=" | "&=" | "|=" | "^=")
    ) && reference > 0
        && matches!(tokens[reference - 1].text.as_str(), ";" | "{" | "}")
        && !in_for_condition(tokens, reference)
    {
        let semi = statement_semi(tokens, reference)?;
        if pure_expr(tokens, reference + 2, semi) {
            return Some((reference, semi, ""));
        }
    }
    None
}

/// Propagate never-reassigned locals with literal initializers, drop
/// locals that are never read (with their simple assignment
/// statements), and drop a dead initial store that a later assignment
/// overwrites before any read on a straight-line path.
#[cfg(test)]
pub(super) fn local_constants(source: &str) -> String {
    local_constants_by(source, None)
}

pub(super) fn local_constants_by(source: &str, deadline: Option<Instant>) -> String {
    let mut current = source.to_owned();
    for _ in 0..64 {
        if past_deadline(deadline) {
            return current;
        }
        let tokens = lex::code(&current);
        let Some(analysis) = parse(&tokens) else { break };
        let mut edits: Vec<Edit> = Vec::new();
        let mut expanded = current.len();
        for (id, decl) in analysis.decls.iter().enumerate() {
            if past_deadline(deadline) {
                return current;
            }
            if decl.kind != DeclKind::Local || decl.multi || decl.ambiguous || decl.in_for {
                continue;
            }
            let mut reads = Vec::new();
            let mut assignments = Vec::new();
            for (index, token) in tokens.iter().enumerate() {
                if token.kind != Kind::Word
                    || token.text != decl.name
                    || index == decl.name_tok
                    || !is_ref(&tokens, index)
                    || resolve_var(&analysis, index, &decl.name) != Resolution::Decl(id)
                {
                    continue;
                }
                if is_assignment(&tokens, index) {
                    assignments.push(index);
                } else if !tokens.get(index + 1).is_some_and(|t| t.text == "(") {
                    reads.push(index);
                }
            }
            // Literal propagation. A label after the declaration can
            // be jumped to from before it, skipping the initializer:
            // reads after the label must keep the variable.
            if assignments.is_empty()
                && !reads.iter().any(|reference| postfix_assignment(&tokens, &analysis, *reference))
                && !(decl.stmt_end_tok + 1..decl.scope_end.min(tokens.len())).any(|k| tokens[k].text == "@")
                && let Some(init) = &decl.init
                && is_literal_for(&decl.ty, &tokens[init.first..init.last])
            {
                let literal = &current[tokens[init.first].start..tokens[init.last - 1].end];
                if !literal.contains('\u{1}') {
                    let mut remaining = false;
                    let mut mine = Vec::new();
                    for reference in &reads {
                        if tokens.get(reference + 1).is_some_and(|t| matches!(t.text.as_str(), "." | "[")) {
                            remaining = true;
                        } else {
                            let grown = expanded + literal.len().saturating_sub(tokens[*reference].end - tokens[*reference].start);
                            if grown > aurora_net::scripts::MAX_SOURCE {
                                return current;
                            }
                            expanded = grown;
                            mine.push((tokens[*reference].start, tokens[*reference].end, literal.to_owned()));
                        }
                    }
                    if !remaining {
                        let slot = stmt_replacement(&tokens, decl.stmt_start_tok).unwrap_or("");
                        mine.push((tokens[decl.stmt_start_tok].start, tokens[decl.stmt_end_tok].end, slot.to_owned()));
                    }
                    edits.extend(mine);
                    continue;
                }
            }
            // Dead local: never read anywhere.
            if reads.is_empty() {
                let init_ok = decl.init.as_ref().is_none_or(|init| pure_expr(&tokens, init.first, init.last));
                if init_ok {
                    let mut statements = Vec::new();
                    let mut removable = true;
                    for reference in &assignments {
                        match removable_assignment(&tokens, *reference) {
                            Some((start_tok, semi_tok, replacement)) => {
                                statements.push((tokens[start_tok].start, tokens[semi_tok].end, replacement.to_owned()))
                            }
                            None => {
                                removable = false;
                                break;
                            }
                        }
                    }
                    if removable {
                        edits.extend(statements);
                        let slot = stmt_replacement(&tokens, decl.stmt_start_tok).unwrap_or("");
                        edits.push((tokens[decl.stmt_start_tok].start, tokens[decl.stmt_end_tok].end, slot.to_owned()));
                        continue;
                    }
                }
            }
            // Dead initial store: the first thing that happens to the
            // local on a straight-line path is a plain `name =`
            // overwrite at a statement start. A read-modify-write
            // (`+=`, `++`, `v = v + 1`) reads the initial value, so
            // it keeps the initializer, as does any conditionally
            // evaluated assignment behind `&&`, `||`, `?` or `:`.
            if let Some(init) = &decl.init
                && pure_expr(&tokens, init.first, init.last)
            {
                let mut dead = false;
                for index in decl.stmt_end_tok + 1..decl.scope_end.min(tokens.len()) {
                    let token = &tokens[index];
                    if token.text == "@"
                        || matches!(token.text.as_str(), "&&" | "||" | "?" | ":")
                        || (token.kind == Kind::Word
                            && matches!(
                                token.text.as_str(),
                                "if" | "else" | "for" | "while" | "do" | "switch" | "jump" | "return" | "state"
                            ))
                    {
                        break;
                    }
                    if token.kind == Kind::Word && token.text == decl.name && is_ref(&tokens, index) {
                        match resolve_var(&analysis, index, &decl.name) {
                            Resolution::Decl(found) if found == id => {
                                if !is_assignment(&tokens, index) {
                                    break;
                                }
                                let plain = tokens.get(index + 1).is_some_and(|t| t.text == "=")
                                    && index > 0
                                    && (matches!(tokens[index - 1].text.as_str(), ";" | "{" | "}")
                                        || (tokens[index - 1].kind == Kind::Word
                                            && matches!(tokens[index - 1].text.as_str(), "else" | "do")));
                                if !plain {
                                    break;
                                }
                                let Some(semi) = statement_semi(&tokens, index + 2) else { break };
                                let rhs_reads_self = (index + 2..semi).any(|k| {
                                    tokens[k].kind == Kind::Word
                                        && tokens[k].text == decl.name
                                        && resolve_var(&analysis, k, &decl.name) == Resolution::Decl(id)
                                });
                                if !rhs_reads_self {
                                    dead = true;
                                }
                                break;
                            }
                            Resolution::Ambiguous => break,
                            _ => {}
                        }
                    }
                }
                if dead {
                    let start = span_start_trimmed(&current, tokens[init.eq_tok].start);
                    edits.push((start, tokens[init.last - 1].end, String::new()));
                }
            }
        }
        if edits.is_empty() {
            break;
        }
        match apply_edits(&current, edits) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}

/// Rewrite `x = x + 1` and `x = 1 + x` (and the `- 1` forms) on
/// integer variables as `++x` / `--x`, only where the whole
/// assignment is delimited so nothing else in the expression changes.
pub(super) fn rewrite_increments(source: &str) -> String {
    let tokens = lex::code(source);
    let Some(analysis) = parse(&tokens) else {
        return source.to_owned();
    };
    let mut edits = Vec::new();
    for i in 0..tokens.len() {
        if tokens[i].kind != Kind::Word || !is_ref(&tokens, i) {
            continue;
        }
        if !tokens.get(i + 1).is_some_and(|t| t.text == "=") {
            continue;
        }
        let name = tokens[i].text.clone();
        // (operator token, number token, other-name token, last token)
        let form = if tokens.get(i + 2).is_some_and(|t| t.kind == Kind::Word && t.text == name)
            && matches!(tokens.get(i + 3).map(|t| t.text.as_str()), Some("+" | "-"))
            && tokens
                .get(i + 4)
                .is_some_and(|t| t.kind == Kind::Number && int_value(&t.text) == Some(1))
        {
            Some((tokens[i + 3].text.clone(), i + 4))
        } else if tokens
            .get(i + 2)
            .is_some_and(|t| t.kind == Kind::Number && int_value(&t.text) == Some(1))
            && tokens.get(i + 3).is_some_and(|t| t.text == "+")
            && tokens.get(i + 4).is_some_and(|t| t.kind == Kind::Word && t.text == name)
        {
            Some(("+".to_owned(), i + 4))
        } else {
            None
        };
        let Some((op, last)) = form else { continue };
        if !tokens
            .get(last + 1)
            .is_some_and(|t| matches!(t.text.as_str(), ";" | "," | ")" | "]"))
        {
            continue;
        }
        let prev_ok = i == 0
            || matches!(tokens[i - 1].text.as_str(), ";" | "{" | "}" | "(" | ":")
            || (tokens[i - 1].kind == Kind::Word && matches!(tokens[i - 1].text.as_str(), "else" | "do"));
        if !prev_ok {
            continue;
        }
        let other = if last == i + 4 && tokens[i + 2].kind == Kind::Word {
            i + 2
        } else {
            i + 4
        };
        if tokens[other].kind != Kind::Word {
            continue;
        }
        let lhs = resolve_var(&analysis, i, &name);
        let rhs = resolve_var(&analysis, other, &name);
        if let (Resolution::Decl(a), Resolution::Decl(b)) = (lhs, rhs)
            && a == b
            && analysis.decls[a].ty == "integer"
        {
            let replacement = format!("{}{name}", if op == "+" { "++" } else { "--" });
            edits.push((tokens[i].start, tokens[last].end, replacement));
        }
    }
    apply_edits(source, edits).unwrap_or_else(|| source.to_owned())
}

fn builtin_fold(name: &str, args: &[Val]) -> Option<Val> {
    Some(match (name, args) {
        // ASCII only: Rust's char count matches neither LSL2's byte
        // length nor Mono's UTF-16 length for non-BMP text.
        ("llStringLength", [Val::Str(s)]) if s.is_ascii() => Val::Int(s.len() as i64),
        ("llGetListLength", [Val::List(items)]) => Val::Int(items.len() as i64),
        ("llList2String", [Val::List(items), Val::Int(index)]) => match items.get(usize::try_from(*index).ok()?)? {
            Val::Str(s) | Val::Key(s) => Val::Str(s.clone()),
            _ => return None,
        },
        ("llList2Integer", [Val::List(items), Val::Int(index)]) => match items.get(usize::try_from(*index).ok()?)? {
            Val::Int(v) => Val::Int(*v),
            Val::Float(v) if v.is_finite() && *v >= i64::MIN as f64 && *v <= i64::MAX as f64 => Val::Int(*v as i64),
            _ => return None,
        },
        ("llList2Float", [Val::List(items), Val::Int(index)]) => Val::Float(items.get(usize::try_from(*index).ok()?)?.numeric()?),
        ("llList2Key", [Val::List(items), Val::Int(index)]) => match items.get(usize::try_from(*index).ok()?)? {
            Val::Str(s) | Val::Key(s) => Val::Key(s.clone()),
            _ => return None,
        },
        ("llList2Vector", [Val::List(items), Val::Int(index)]) => match items.get(usize::try_from(*index).ok()?)? {
            Val::Vector(v) => Val::Vector(*v),
            _ => return None,
        },
        ("llList2Rot", [Val::List(items), Val::Int(index)]) => match items.get(usize::try_from(*index).ok()?)? {
            Val::Rot(v) => Val::Rot(*v),
            _ => return None,
        },
        ("llList2List", [Val::List(items), Val::Int(start), Val::Int(end)]) => {
            let start = usize::try_from(*start).ok()?;
            let end = usize::try_from(*end).ok()?;
            if start > end || end >= items.len() {
                return None;
            }
            Val::List(items[start..=end].to_vec())
        }
        ("llToUpper", [Val::Str(s)]) if s.is_ascii() => Val::Str(s.to_ascii_uppercase()),
        ("llToLower", [Val::Str(s)]) if s.is_ascii() => Val::Str(s.to_ascii_lowercase()),
        _ => return None,
    })
}

/// Fold pure builtin calls whose arguments are all constant
/// expressions, for the list/string accessors above.
#[cfg(test)]
pub(super) fn fold_builtin_calls(source: &str) -> String {
    fold_builtin_calls_by(source, None)
}

pub(super) fn fold_builtin_calls_by(source: &str, deadline: Option<Instant>) -> String {
    let mut current = source.to_owned();
    for _ in 0..16 {
        if past_deadline(deadline) {
            return current;
        }
        let tokens = lex::code(&current);
        // Inert on a script the analysis cannot parse, like every
        // other pass in this module.
        if parse(&tokens).is_none() {
            return current;
        }
        let mut edits = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            if token.kind != Kind::Word
                || !tokens.get(index + 1).is_some_and(|t| t.text == "(")
                || !matches!(
                    token.text.as_str(),
                    "llStringLength"
                        | "llGetListLength"
                        | "llList2String"
                        | "llList2Integer"
                        | "llList2Float"
                        | "llList2Key"
                        | "llList2Vector"
                        | "llList2Rot"
                        | "llList2List"
                        | "llToUpper"
                        | "llToLower"
                )
            {
                continue;
            }
            let Some(close) = lex::close(&tokens, index + 1, "(", ")") else {
                continue;
            };
            if tokens.get(close + 1).is_some_and(|t| matches!(t.text.as_str(), "." | "[")) {
                continue;
            }
            let ranges: Vec<(usize, usize)> = if index + 2 == close {
                Vec::new()
            } else {
                split_commas(&tokens, index + 2, close)
            };
            let mut args = Vec::new();
            let mut constant = true;
            for (start, end) in ranges {
                match eval_const(&tokens, start, end) {
                    Some(value) => args.push(value),
                    None => {
                        constant = false;
                        break;
                    }
                }
            }
            if !constant {
                continue;
            }
            let Some(value) = builtin_fold(&token.text, &args) else { continue };
            let Some(text) = emit_val(&value) else { continue };
            edits.push((token.start, tokens[close].end, text));
        }
        if edits.is_empty() {
            break;
        }
        match apply_edits(&current, edits) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}

/// The end of the expression starting at `start`: the first `;`, `,`
/// or `:` at depth zero, or a closing bracket that ends the context.
fn expr_end(tokens: &[Token], start: usize) -> usize {
    let mut depths = Depths::default();
    for k in start..tokens.len() {
        let text = tokens[k].text.as_str();
        if matches!(text, ")" | "]" | "}") && depths.all_zero() {
            return k;
        }
        depths.step(tokens, k, k == start);
        if matches!(text, ";" | "," | ":") && depths.all_zero() {
            return k;
        }
    }
    tokens.len()
}

/// Whether a condition's truth value is known: a constant integer, or
/// a short-circuit form whose other operand is pure. The shortcut
/// only applies when `&&`/`||` is the sole top-level operator: with
/// two of them (`0 && a || b`, `a || b && 0`) precedence decides which
/// operand the constant actually short-circuits, so nothing is known.
fn truthiness(tokens: &[Token], start: usize, end: usize) -> Option<bool> {
    if let Some(Val::Int(v)) = eval_const(tokens, start, end) {
        return Some(v != 0);
    }
    let int_at = |from: usize, to: usize| match eval_const(tokens, from, to) {
        Some(Val::Int(v)) => Some(v),
        _ => None,
    };
    let mut sole: Option<(usize, &str)> = None;
    let mut multiple = false;
    let (mut paren, mut bracket, mut brace) = (0i32, 0i32, 0i32);
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text.as_str() {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "{" => brace += 1,
            "}" => brace -= 1,
            "&&" | "||" if paren == 0 && bracket == 0 && brace == 0 => {
                if sole.is_some() {
                    multiple = true;
                }
                sole = Some((index, if token.text == "&&" { "&&" } else { "||" }));
            }
            _ => {}
        }
    }
    if multiple {
        return None;
    }
    let (op_at, op) = sole?;
    let (left, right) = ((start, op_at), (op_at + 1, end));
    match op {
        "&&" => {
            let shortcut = (int_at(left.0, left.1) == Some(0) && pure_expr(tokens, right.0, right.1))
                || (int_at(right.0, right.1) == Some(0) && pure_expr(tokens, left.0, left.1));
            shortcut.then_some(false)
        }
        _ => {
            let shortcut = (int_at(left.0, left.1).is_some_and(|v| v != 0) && pure_expr(tokens, right.0, right.1))
                || (int_at(right.0, right.1).is_some_and(|v| v != 0) && pure_expr(tokens, left.0, left.1));
            shortcut.then_some(true)
        }
    }
}

/// Apply the widest non-overlapping edits first (a dead-branch rewrite
/// beats the fold inside its condition, for example).
fn apply_widest(source: &str, mut edits: Vec<Edit>) -> Option<String> {
    edits.sort_by(|a, b| (b.1 - b.0).cmp(&(a.1 - a.0)).then(a.0.cmp(&b.0)));
    let mut accepted: Vec<Edit> = Vec::new();
    for edit in edits {
        if accepted.iter().all(|kept| edit.1 <= kept.0 || edit.0 >= kept.1) {
            accepted.push(edit);
        }
    }
    apply_edits(source, accepted)
}

/// Fold constant expressions in delimited ranges (call arguments,
/// parenthesized subexpressions, initializers, assignments, returns
/// and conditions), remove branches whose condition is provably
/// constant, and drop statements after a `return` in the same block
/// (unless a label there could be jumped to).
#[cfg(test)]
pub(super) fn fold_constants(source: &str) -> String {
    fold_constants_by(source, None)
}

pub(super) fn fold_constants_by(source: &str, deadline: Option<Instant>) -> String {
    let mut current = source.to_owned();
    for _ in 0..24 {
        if past_deadline(deadline) {
            return current;
        }
        let tokens = lex::code(&current);
        // Inert on a script the analysis cannot parse, like every
        // other pass in this module.
        let Some(analysis) = parse(&tokens) else {
            return current;
        };
        let (Some(brace_map), Some(paren_map)) = (close_map(&tokens, "{", "}"), close_map(&tokens, "(", ")")) else {
            break;
        };
        let mut edits: Vec<Edit> = Vec::new();
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for (open, close) in &paren_map {
            if *close > *open + 1 {
                ranges.extend(split_commas(&tokens, open + 1, *close));
            }
        }
        for decl in &analysis.decls {
            if let Some(init) = &decl.init {
                ranges.push((init.first, init.last));
            }
        }
        for (index, token) in tokens.iter().enumerate() {
            if token.text == "=" {
                let end = expr_end(&tokens, index + 1);
                if index + 1 < end {
                    ranges.push((index + 1, end));
                }
            }
            if token.kind == Kind::Word
                && token.text == "return"
                && let Some(semi) = statement_semi(&tokens, index + 1)
                && index + 1 < semi
            {
                ranges.push((index + 1, semi));
            }
        }
        for (start, end) in ranges {
            if past_deadline(deadline) {
                return current;
            }
            if end - start == 1 && matches!(tokens[start].kind, Kind::Number | Kind::String) {
                continue;
            }
            if end - start == 2 && matches!(tokens[start].text.as_str(), "-" | "+") && tokens[start + 1].kind == Kind::Number {
                continue;
            }
            let Some(value) = eval_const(&tokens, start, end) else { continue };
            let Some(text) = emit_val(&value) else { continue };
            let span = (tokens[start].start, tokens[end - 1].end);
            if current[span.0..span.1] != text {
                edits.push((span.0, span.1, text));
            }
        }
        // The `while` of a do-while is not a loop statement to remove.
        let mut do_whiles = HashSet::new();
        for (index, token) in tokens.iter().enumerate() {
            if token.kind == Kind::Word
                && token.text == "do"
                && let Some(body_end) = statement_end(&tokens, index + 1, &brace_map, &paren_map, 0)
                && tokens.get(body_end).is_some_and(|t| t.text == "while")
            {
                do_whiles.insert(body_end);
            }
        }
        // A label in a removed range could be jumped to from live code
        // (labels are function-scoped in LSL): never remove one, as the
        // after-`return` scan below already refuses to.
        let has_label = |from: usize, to: usize| tokens.get(from..to).is_some_and(|range| range.iter().any(|t| t.text == "@"));
        for (index, token) in tokens.iter().enumerate() {
            if token.kind != Kind::Word || !matches!(token.text.as_str(), "if" | "while" | "for") {
                continue;
            }
            let Some(open) = tokens.get(index + 1).filter(|t| t.text == "(") else {
                continue;
            };
            let _ = open;
            let Some(close) = paren_map.get(&(index + 1)).copied() else {
                continue;
            };
            if token.text == "if" {
                let Some(truthy) = truthiness(&tokens, index + 2, close) else {
                    continue;
                };
                let Some(then_end) = statement_end(&tokens, close + 1, &brace_map, &paren_map, 0) else {
                    continue;
                };
                let (else_start, total_end) = if tokens.get(then_end).is_some_and(|t| t.kind == Kind::Word && t.text == "else") {
                    let Some(else_end) = statement_end(&tokens, then_end + 1, &brace_map, &paren_map, 0) else {
                        continue;
                    };
                    (Some(then_end + 1), else_end)
                } else {
                    (None, then_end)
                };
                let removed = if truthy {
                    else_start.is_some_and(|start| has_label(start, total_end))
                } else if else_start.is_some() {
                    has_label(close + 1, then_end)
                } else {
                    has_label(index, total_end)
                };
                if removed {
                    continue;
                }
                let replacement = if truthy {
                    current[tokens[close + 1].start..tokens[then_end - 1].end].to_owned()
                } else if let Some(start) = else_start {
                    current[tokens[start].start..tokens[total_end - 1].end].to_owned()
                } else {
                    ";".to_owned()
                };
                edits.push((tokens[index].start, tokens[total_end - 1].end, replacement));
            } else if token.text == "while" {
                if do_whiles.contains(&index) || truthiness(&tokens, index + 2, close) != Some(false) {
                    continue;
                }
                let Some(stmt_end) = statement_end(&tokens, close + 1, &brace_map, &paren_map, 0) else {
                    continue;
                };
                if has_label(index, stmt_end) {
                    continue;
                }
                edits.push((tokens[index].start, tokens[stmt_end - 1].end, ";".to_owned()));
            } else {
                // for (init; cond; incr): only a provably false
                // condition, and only an expression (not declaration)
                // init, whose evaluation is preserved as a statement.
                let mut semis = Vec::new();
                let mut depth = 0i32;
                for (k, scanned) in tokens.iter().enumerate().take(close).skip(index + 2) {
                    match scanned.text.as_str() {
                        "(" | "[" | "{" => depth += 1,
                        ")" | "]" | "}" => depth -= 1,
                        ";" if depth == 0 => semis.push(k),
                        _ => {}
                    }
                }
                if semis.len() != 2 || truthiness(&tokens, semis[0] + 1, semis[1]) != Some(false) {
                    continue;
                }
                let (init_start, init_end) = (index + 2, semis[0]);
                if init_start < init_end && is_type(&tokens[init_start].text) {
                    continue;
                }
                let Some(stmt_end) = statement_end(&tokens, close + 1, &brace_map, &paren_map, 0) else {
                    continue;
                };
                if has_label(close + 1, stmt_end) {
                    continue;
                }
                let replacement = if init_start == init_end {
                    ";".to_owned()
                } else {
                    // A comma list is only valid inside a for header,
                    // so each initializer becomes its own statement,
                    // braced together when there are several (the
                    // loop may be an unbraced body).
                    let parts: Vec<String> = split_commas(&tokens, init_start, init_end)
                        .into_iter()
                        .filter(|(start, end)| start < end)
                        .map(|(start, end)| format!("{};", &current[tokens[start].start..tokens[end - 1].end]))
                        .collect();
                    if parts.len() == 1 {
                        parts[0].clone()
                    } else {
                        format!("{{{}}}", parts.concat())
                    }
                };
                edits.push((tokens[index].start, tokens[stmt_end - 1].end, replacement));
            }
        }
        // Unreachable statements after a direct-block `return`.
        for (index, token) in tokens.iter().enumerate() {
            if token.kind != Kind::Word || token.text != "return" || index == 0 {
                continue;
            }
            if !matches!(tokens[index - 1].text.as_str(), ";" | "{" | "}") {
                continue;
            }
            let Some(semi) = statement_semi(&tokens, index + 1) else { continue };
            let enclosing = brace_map
                .iter()
                .filter(|(open, close)| **open < index && index < **close)
                .min_by_key(|(open, close)| **close - **open);
            let Some((_, block_close)) = enclosing else { continue };
            let block_close = *block_close;
            if semi + 1 >= block_close {
                continue;
            }
            let mut depth = 0i32;
            let mut stop = block_close;
            let mut aborted = false;
            for (j, scanned) in tokens.iter().enumerate().take(block_close).skip(semi + 1) {
                if scanned.text == "@" {
                    aborted = true;
                    break;
                }
                if depth == 0 && scanned.kind == Kind::Word && matches!(scanned.text.as_str(), "case" | "default") {
                    stop = j;
                    break;
                }
                match scanned.text.as_str() {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth -= 1,
                    _ => {}
                }
            }
            if !aborted && stop > semi + 1 {
                edits.push((tokens[semi].end, tokens[stop].start, String::new()));
            }
        }
        if edits.is_empty() {
            break;
        }
        match apply_widest(&current, edits) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_initializers_are_dropped_only_for_exact_defaults() {
        let source = "integer g_default = 0;\ninteger g_kept = 1;\nstring g_text = \"\";\nvector g_zero = <0, 0, 0>;\nrotation g_identity = <0, 0, 0, 1>;\nlist g_empty = [];\nfloat g_float = 0.0;\ndefault { state_entry() { integer local_default = 0; integer local_kept = -0; llSay(0, (string)(g_default + g_kept + local_default + local_kept) + g_text + (string)g_float); } }";
        let result = remove_defaults(source);
        assert!(result.contains("integer g_default;"), "{result}");
        assert!(result.contains("integer g_kept = 1;"), "{result}");
        assert!(result.contains("string g_text;"), "{result}");
        assert!(result.contains("vector g_zero;"), "{result}");
        assert!(result.contains("rotation g_identity;"), "{result}");
        assert!(result.contains("list g_empty;"), "{result}");
        assert!(result.contains("float g_float;"), "{result}");
        assert!(result.contains("integer local_default;"), "{result}");
        assert!(result.contains("integer local_kept = -0;"), "{result}");
    }

    #[test]
    fn redundant_casts_follow_the_operand_type_and_shadowing() {
        let source = "integer count_value = 3;\nfloat ratio_value = 1.5;\nlist items_list = [1, 2];\nvector fetch_position() { return llGetPos(); }\ndefault { state_entry() { integer local_count = (integer)count_value; float local_ratio = (integer)ratio_value; integer seven = (integer)7; float widened = (float)7; integer first = (integer)items_list[0]; list whole = (list)items_list[0]; vector spot = (vector)fetch_position(); vector pos = (vector)llGetPos(); llSay(0, (string)(local_count + seven + first)); } }";
        let result = remove_casts(source);
        assert!(result.contains("= count_value;"), "{result}");
        assert!(result.contains("= (integer)ratio_value;"), "{result}");
        assert!(result.contains("= 7;"), "{result}");
        assert!(result.contains("= (float)7;"), "{result}");
        assert!(result.contains("= (integer)items_list[0];"), "{result}");
        assert!(result.contains("= items_list[0];"), "{result}");
        assert!(result.contains("= fetch_position();"), "{result}");
        assert!(result.contains("= llGetPos();"), "{result}");
    }

    #[test]
    fn casts_respect_a_shadowed_local_type() {
        let source = "integer shaded = 1;\ndefault { state_entry() { float shaded = 2.5; integer read = (integer)shaded; llSay(0, (string)read); } }";
        assert!(remove_casts(source).contains("(integer)shaded"), "{}", remove_casts(source));
        let outside = "integer shaded = 1;\ndefault { state_entry() { integer read = (integer)shaded; llSay(0, (string)read); } }";
        assert!(remove_casts(outside).contains("= shaded"), "{}", remove_casts(outside));
    }

    #[test]
    fn constant_globals_are_substituted_and_removed_only_when_never_assigned() {
        let source = "integer channel_value = 42;\ninteger mutable_value = 1;\ninteger derived_value = channel_value;\ndefault { state_entry() { mutable_value = 2; llSay(channel_value, (string)(mutable_value + derived_value)); } }";
        let result = const_globals(source);
        assert!(!result.contains("channel_value"), "{result}");
        assert!(!result.contains("derived_value"), "{result}");
        assert!(result.contains("mutable_value = 2"), "{result}");
        assert!(result.contains("llSay(42,"), "{result}");
    }

    #[test]
    fn constant_globals_do_not_replace_shadowed_references() {
        let source = "integer shared_name = 7;\ndefault { state_entry() { integer shared_name = 9; llSay(0, (string)shared_name); } touch_start(integer num_deteched) { llSay(0, (string)shared_name); } }";
        let result = const_globals(source);
        assert!(result.contains("integer shared_name = 9"), "{result}");
        assert!(result.contains("llSay(0, (string)shared_name); } touch_start"), "{result}");
        assert!(result.contains("(string)7"), "{result}");
    }

    #[test]
    fn inline_copies_a_single_use_void_helper_and_removes_it() {
        let source = "integer greeting_value = 1;\nannounce_message(integer channel_here) { llSay(channel_here, \"hello\"); }\ndefault { state_entry() { announce_message(greeting_value); } }";
        let result = inline_helpers(source);
        assert!(!result.contains("announce_message"), "{result}");
        assert!(result.contains("llSay(greeting_value, \"hello\")"), "{result}");
        let cast_arg = "integer greeting_value = 1;\nannounce_message(integer channel_here) { llSay(channel_here, \"hello\"); }\ndefault { state_entry() { announce_message((integer)greeting_value); } }";
        let inlined = inline_helpers(cast_arg);
        assert!(!inlined.contains("announce_message"), "{inlined}");
        assert!(inlined.contains("llSay((integer)greeting_value, \"hello\")"), "{inlined}");
    }

    #[test]
    fn inline_requires_an_exact_argument_type_and_a_simple_primary_for_member_access() {
        let typed = "announce_ratio(float ratio_value) { llSay(0, (string)ratio_value); }\ndefault { state_entry() { integer channel_value = 1; announce_ratio(channel_value); } }";
        assert_eq!(inline_helpers(typed), typed);
        let member = "announce_axis(vector axis_value) { llSay(0, (string)axis_value.x); }\ndefault { state_entry() { vector some_vector = <1, 2, 3>; announce_axis((vector)some_vector); } }";
        assert_eq!(inline_helpers(member), member);
    }

    #[test]
    fn inline_keeps_helpers_that_write_through_a_parameter() {
        // Writing a component of the parameter would, inlined, write
        // the caller's variable: the parameter is the callee's copy.
        let component = "set_axis(vector axis_value) { axis_value.x = 9.0; }\ndefault { state_entry() { vector some_vector = <1, 2, 3>; set_axis(some_vector); } }";
        assert_eq!(inline_helpers(component), component);
        let element = "touch_first(list list_value) { list_value[0] = 9; }\ndefault { state_entry() { list some_list = [1, 2]; touch_first(some_list); } }";
        assert_eq!(inline_helpers(element), element);
        // The body writing the argument global through a component
        // before reading the parameter would change the inlined read.
        let arg_write = "vector axis_global = <1, 2, 3>;\nshow_axis(vector axis_value) { axis_global.x = 9.0; llSay(0, (string)axis_value); }\ndefault { state_entry() { show_axis(axis_global); } }";
        assert_eq!(inline_helpers(arg_write), arg_write);
    }

    #[test]
    fn inline_batches_independent_helpers_and_follows_chains() {
        let source = "first_helper() { llSay(0, \"a\"); }\nsecond_helper() { llSay(0, \"b\"); }\ndefault { state_entry() { first_helper(); second_helper(); } }";
        let result = inline_helpers(source);
        assert!(!result.contains("first_helper") && !result.contains("second_helper"), "{result}");
        assert!(result.contains("\"a\"") && result.contains("\"b\""), "{result}");
        let chained =
            "inner_helper() { llSay(0, \"in\"); }\nouter_helper() { inner_helper(); }\ndefault { state_entry() { outer_helper(); } }";
        let chained_result = inline_helpers(chained);
        assert!(
            !chained_result.contains("inner_helper") && !chained_result.contains("outer_helper"),
            "{chained_result}"
        );
        assert!(chained_result.contains("\"in\""), "{chained_result}");
    }

    #[test]
    fn inline_keeps_helpers_that_are_reused_returning_or_side_effectful() {
        let reused = "announce_message(integer channel_here) { llSay(channel_here, \"hello\"); }\ndefault { state_entry() { announce_message(0); announce_message(1); } }";
        assert_eq!(inline_helpers(reused), reused);
        let returning = "integer compute_value(integer input_value) { return input_value; }\ndefault { state_entry() { llSay(0, (string)compute_value(1)); } }";
        assert_eq!(inline_helpers(returning), returning);
        let side_effect = "integer next_value() { return 1; }\nannounce_message(integer channel_here) { llSay(channel_here, \"hello\"); }\ndefault { state_entry() { announce_message(next_value()); } }";
        assert_eq!(inline_helpers(side_effect), side_effect);
        let twice_used_param = "announce_twice(integer channel_here) { llSay(channel_here, \"a\"); llSay(channel_here, \"b\"); }\ndefault { state_entry() { integer channel_here = 0; announce_twice(channel_here); } }";
        assert_eq!(inline_helpers(twice_used_param), twice_used_param);
    }

    #[test]
    fn short_names_rename_by_scope_and_avoid_existing_names() {
        let source = "integer a = 1;\ninteger global_counter = 2;\ninteger sibling_value = 3;\ndefault { state_entry() { integer local_counter = global_counter; { integer sibling_value = 4; llSay(0, (string)sibling_value); } llSay(0, (string)(local_counter + sibling_value + a)); } }";
        let result = short_names(source);
        // every long name is gone, the pre-existing one-letter name stays
        assert!(!result.contains("global_counter"), "{result}");
        assert!(!result.contains("local_counter"), "{result}");
        assert!(result.contains("integer a = 1"), "{result}");
        // the outer reference still reads the global (renamed), the
        // block-local one its own declaration
        assert!(result.contains("integer d = b;"), "{result}");
        assert!(result.contains("(d + c + a)"), "{result}");
        assert_eq!(result.matches("llSay").count(), 2, "{result}");
    }

    #[test]
    fn short_names_keep_events_labels_and_fields() {
        let source = "integer position_value = 1;\ndefault { state_entry() { vector place_holder = <1, 2, 3>; float axis_value = place_holder.x; @done_here; jump done_here; llSay(0, (string)(position_value + (integer)axis_value)); } }";
        let result = short_names(source);
        assert!(result.contains("state_entry()"), "{result}");
        assert!(result.contains("@done_here"), "{result}");
        assert!(result.contains("jump done_here"), "{result}");
        assert!(result.contains(".x"), "{result}");
        assert!(!result.contains("position_value"), "{result}");
        assert!(!result.contains("place_holder"), "{result}");
    }

    #[test]
    fn passes_leave_strings_and_unparseable_source_alone() {
        let source =
            "integer some_value = 0;\ndefault { state_entry() { llSay(0, \"some_value = (integer)some_value; integer t = 0;\"); } }";
        let result = short_names(&remove_casts(&remove_defaults(source)));
        assert!(result.contains("\"some_value = (integer)some_value; integer t = 0;\""), "{result}");
        for pass in [
            remove_defaults as fn(&str) -> String,
            remove_casts,
            const_globals,
            inline_helpers,
            short_names,
            fold_constants,
            local_constants,
            rewrite_increments,
            fold_builtin_calls,
        ] {
            assert_eq!(pass("not lsl at all"), "not lsl at all");
        }
    }

    #[test]
    fn unequal_string_comparisons_are_not_folded() {
        // LSO `!=` on strings returns a strcmp-style value: folding
        // `"a" != "b"` to 1 would flip a branch testing its bits.
        let source = "default { state_entry() { if (~(\"a\" != \"b\")) { llSay(0, \"lso\"); } else { llSay(0, \"mono\"); } if (\"a\" == \"a\") { llSay(0, \"same\"); } if (\"a\" != \"a\") { llSay(0, \"diff\"); } } }";
        let result = fold_constants(source);
        assert!(result.contains("\"a\" != \"b\""), "unequal != stays unfolded: {result}");
        assert!(result.contains("\"same\""), "equal == still folds: {result}");
        assert!(!result.contains("\"diff\""), "equal != still folds to 0: {result}");
    }

    #[test]
    fn negating_the_minimum_integer_is_not_folded() {
        assert_eq!(apply_unary("-", Val::Int(i32::MIN as i64)), None);
        let source = "default { state_entry() { if (-(0x80000000) < 0.0) { llSay(0, \"neg\"); } else { llSay(0, \"other\"); } } }";
        let result = fold_constants(source);
        assert!(result.contains("0x80000000"), "the negation is left unfolded: {result}");
        assert!(result.contains("neg") && result.contains("other"), "both branches stay: {result}");
    }

    #[test]
    fn folding_evaluates_literals_and_removes_dead_branches() {
        let source = "default { state_entry() { llSay(0, (string)(1 + 2 * 3)); llSay(0, \"a\" + \"b\"); if (0) { llSay(0, \"never\"); } else { llSay(0, \"yes\"); } if (1 == 1) { llSay(0, \"also\"); } llSay(0, (string)(1 / 0)); } }";
        let result = fold_constants(source);
        assert!(result.contains("\"7\""), "{result}");
        assert!(result.contains("\"ab\""), "{result}");
        assert!(!result.contains("never"), "{result}");
        assert!(result.contains("\"yes\"") && result.contains("\"also\""), "{result}");
        assert!(result.contains("1 / 0"), "division by zero is left: {result}");
    }

    #[test]
    fn truthiness_shortcuts_only_a_sole_top_level_operator() {
        let kept = "integer first_flag = 1;\ninteger second_flag = 1;\ndefault { state_entry() { if (0 && first_flag || second_flag) { llSay(0, \"maybe\"); } if (first_flag || second_flag && 0) { llSay(0, \"also maybe\"); } } }";
        let result = fold_constants(kept);
        assert!(result.contains("maybe") && result.contains("also maybe"), "{result}");
        assert!(result.contains("0 && first_flag || second_flag"), "{result}");
        let folded = "integer first_flag = 1;\ndefault { state_entry() { if (0 && first_flag) { llSay(0, \"never\"); } else { llSay(0, \"yes\"); } if (1 || first_flag) { llSay(0, \"also\"); } } }";
        let result = fold_constants(folded);
        assert!(!result.contains("never"), "{result}");
        assert!(result.contains("\"yes\"") && result.contains("\"also\""), "{result}");
    }

    #[test]
    fn folding_respects_i32_bounds_and_emits_floats_with_a_point() {
        let source = "default { state_entry() { float big_value = 10000000000000000.0 * 10.0; llSay(0, (string)(2147483647 + 1)); llSay(0, (string)-2147483648); llSay(0, (string)big_value); } }";
        let result = fold_constants(source);
        assert!(result.contains("2147483647 + 1"), "out of i32 range is not folded: {result}");
        assert!(result.contains("\"-2147483648\""), "{result}");
        // Binary32 arithmetic, as LSL computes it: 1e16 * 10 rounds
        // to the nearest float32, not the exact f64 product.
        assert!(result.contains("= 99999998430674940.0;"), "{result}");
    }

    #[test]
    fn folding_removes_unreachable_code_after_return_only_without_labels() {
        let source = "integer compute_value(integer input_value) { return input_value; llSay(0, \"never\"); }\ndefault { state_entry() { llSay(0, (string)compute_value(1)); } }";
        let result = fold_constants(source);
        assert!(!result.contains("never"), "{result}");
        let labelled = "default { state_entry() { return; llSay(0, \"maybe\"); @done_here; } }";
        assert!(fold_constants(labelled).contains("maybe"), "{}", fold_constants(labelled));
    }

    #[test]
    fn folding_keeps_dead_branches_that_hold_a_jump_label() {
        let labelled_while = "default { state_entry() { jump skip_here; while (0) { @skip_here; llSay(0, \"maybe\"); } } }";
        assert!(
            fold_constants(labelled_while).contains("@skip_here"),
            "{}",
            fold_constants(labelled_while)
        );
        let labelled_else =
            "default { state_entry() { jump skip_here; if (1) { llSay(0, \"yes\"); } else { @skip_here; llSay(0, \"maybe\"); } } }";
        assert!(
            fold_constants(labelled_else).contains("@skip_here"),
            "{}",
            fold_constants(labelled_else)
        );
        let labelled_then = "default { state_entry() { jump skip_here; if (0) { @skip_here; llSay(0, \"maybe\"); } } }";
        assert!(
            fold_constants(labelled_then).contains("@skip_here"),
            "{}",
            fold_constants(labelled_then)
        );
    }

    #[test]
    fn deeply_nested_states_fail_the_parse_instead_of_the_thread() {
        let mut source = String::from("default { ");
        for _ in 0..200 {
            source.push_str("state nested { ");
        }
        for _ in 0..200 {
            source.push_str("} ");
        }
        source.push('}');
        assert_eq!(fold_constants(&source), source);
    }

    #[test]
    fn folding_keeps_a_do_while_terminator() {
        let source = "default { state_entry() { integer count_value = 0; do { count_value = count_value + 1; } while (0); llSay(0, (string)count_value); while (0) { llSay(0, \"never\"); } } }";
        let result = fold_constants(source);
        assert!(result.contains("while (0);"), "{result}");
        assert!(!result.contains("never"), "{result}");
    }

    #[test]
    fn local_constants_propagate_and_clear_dead_locals() {
        let source = "default { state_entry() { integer channel_local = 7; integer unused_local = 3; integer kept_local = llGetListLength([]); llSay(channel_local, (string)kept_local); } }";
        let result = local_constants(source);
        assert!(result.contains("llSay(7,"), "{result}");
        assert!(!result.contains("channel_local"), "{result}");
        assert!(!result.contains("unused_local"), "{result}");
        assert!(result.contains("kept_local = llGetListLength([])"), "{result}");
    }

    #[test]
    fn local_constants_drop_a_dead_initial_store() {
        let source = "default { state_entry() { integer tally_value = 1; tally_value = 2; llSay(0, (string)tally_value); } }";
        let result = local_constants(source);
        assert!(result.contains("integer tally_value;"), "{result}");
        assert!(result.contains("tally_value = 2;"), "{result}");
        let branched =
            "default { state_entry() { integer tally_value = 1; if (tally_value) { tally_value = 2; } llSay(0, (string)tally_value); } }";
        assert!(local_constants(branched).contains("= 1;"), "{}", local_constants(branched));
    }

    #[test]
    fn dead_locals_keep_unbraced_bodies_and_dividing_assignments() {
        // Deleting an unbraced if body must leave a statement slot.
        let source = "default { state_entry() { integer unused_value = 0; integer counter_value = llGetListLength([]); if (counter_value) unused_value++; else llSay(0, \"x\"); llSay(0, (string)counter_value); } }";
        let result = local_constants(source);
        assert!(result.contains("if (counter_value) ; else"), "{result}");
        assert!(!result.contains("unused_value++"), "{result}");
        // A dividing compound assignment traps when removed: keep it.
        let source = "default { state_entry() { integer unused_value = 1; unused_value /= 0; llSay(0, \"hi\"); } }";
        let result = local_constants(source);
        assert!(result.contains("unused_value /= 0;"), "{result}");
        // An increment inside another expression is not a statement.
        let source =
            "default { state_entry() { integer unused_value = 1; integer kept_value = unused_value++; llSay(0, (string)kept_value); } }";
        let result = local_constants(source);
        assert!(result.contains("unused_value++"), "{result}");
        // An increment in a `for` condition decides looping: the
        // semicolon before it is the header separator, not a
        // statement boundary, so the condition (and the local) stay.
        for source in [
            "default { state_entry() { integer counter_value = 1; for (; counter_value++; ) { } } }",
            "default { state_entry() { integer counter_value = 1; for (; ++counter_value; ) { } } }",
            "default { state_entry() { integer counter_value = 1; for (; counter_value = 0; ) { } } }",
        ] {
            let result = local_constants(source);
            assert!(result.contains("counter_value"), "{result}");
            assert!(result.contains("for ("), "{result}");
            assert!(!result.contains("for (; )"), "{result}");
            assert!(!result.contains("for (; ; )"), "{result}");
        }
        // The same increment in the update clause is value-unused
        // and still removable.
        let source = "default { state_entry() { integer counter_value = 1; for (; counter_value < 3; counter_value++) { } } }";
        let result = local_constants(source);
        assert!(result.contains("counter_value < 3"), "{result}");
        // In a braced loop body an increment is an ordinary
        // statement again (the scan stops at the brace), and an
        // unbraced body keeps its empty-statement slot.
        let source = "default { state_entry() { integer counter_value = 1; for (;;) { counter_value++; } } }";
        let result = local_constants(source);
        assert!(!result.contains("counter_value++"), "{result}");
        let source = "default { state_entry() { integer counter_value = 1; for (;;) counter_value++; } }";
        let result = local_constants(source);
        assert!(result.contains("for (;;) ;"), "{result}");
        assert!(!result.contains("counter_value++"), "{result}");
    }

    #[test]
    fn remainder_assignment_counts_as_a_write_for_constant_globals() {
        // The lexer splits %= into % and =, so the write guards must
        // recognize the pair or the mutable global is propagated.
        let source = "integer value = 5;\ndefault { state_entry() { value %= 2; llOwnerSay((string)value); } }";
        let result = const_globals(source);
        assert!(result.contains("value %= 2;"), "{result}");
        assert!(result.contains("(string)value"), "{result}");
    }

    #[test]
    fn hex_literals_wrap_to_signed_32_bit_when_folded() {
        let source = "default { state_entry() { llSay(0, (string)(0xffffffff + 1.0)); } }";
        let result = fold_constants(source);
        assert!(result.contains("(string)(0.0)"), "{result}");
        assert!(!result.contains("4294967296"), "{result}");
    }

    #[test]
    fn ll_get_timestamp_keeps_its_integer_cast() {
        let source = "default { state_entry() { integer t = (integer)llGetTimestamp(); llSay(0, (string)t); } }";
        let result = remove_casts(source);
        assert!(result.contains("(integer)llGetTimestamp()"), "{result}");
    }

    #[test]
    fn key_literals_do_not_propagate_into_lists() {
        let source = "default { state_entry() { key k = \"\"; list l = [k]; llOwnerSay((string)llGetListEntryType(l, 0)); } }";
        let result = local_constants(source);
        assert!(result.contains("[k]"), "{result}");
        assert!(!result.contains("[\"\"]"), "{result}");
    }

    #[test]
    fn list_literals_need_literal_vector_components_to_propagate() {
        let source = "default { state_entry() { integer x = 1; list l = [<x, 0, 0>]; x = 2; llOwnerSay((string)l); } }";
        let result = local_constants(source);
        assert!(!result.contains("llOwnerSay((string)[<x, 0, 0>])"), "{result}");
    }

    #[test]
    fn key_values_fold_with_an_explicit_key_cast() {
        let source = "default { state_entry() { list l = [(key)\"\"]; llOwnerSay((string)llGetListEntryType(l, 0)); } }";
        let result = fold_constants(source);
        assert!(result.contains("(key)\"\""), "{result}");
    }

    #[test]
    fn float_folding_rounds_through_binary32() {
        let source = "default { state_entry() { llSay(0, (string)((16777216.0 + 1.0) - 16777216.0)); } }";
        let result = fold_constants(source);
        assert!(result.contains("(string)(0.0)"), "{result}");
    }

    #[test]
    fn logical_operators_share_one_precedence_level() {
        let source = "default { state_entry() { llSay(0, (string)(1 || 1 && 0)); } }";
        let result = fold_constants(source);
        assert!(result.contains("llSay(0, \"0\")"), "{result}");
        assert!(!result.contains("llSay(0, \"1\")"), "{result}");
    }

    #[test]
    fn inlining_keeps_a_helper_whose_call_follows_the_parameter_use() {
        // LSL evaluates right to left: mutate() runs before p is
        // read, so substituting the global g would read its new value.
        let source = "integer g = 1;\ninteger mutate() { g = 2; return 0; }\nshow(integer p) { integer z = p + mutate(); llOwnerSay((string)z); }\ndefault { state_entry() { show(g); } }";
        assert_eq!(inline_helpers(source), source);
    }

    #[test]
    fn a_folded_for_init_becomes_separate_statements() {
        let source = "integer a_value = 0;\ninteger b_value = 0;\ndefault { state_entry() { for (a_value = 1, b_value = 2; 0; ) { llSay(0, \"never\"); } llSay(0, \"yes\"); } }";
        let result = fold_constants(source);
        assert!(result.contains("a_value = 1;"), "{result}");
        assert!(result.contains("b_value = 2;"), "{result}");
        assert!(!result.contains("a_value = 1, b_value = 2;"), "{result}");
    }

    #[test]
    fn inlining_keeps_a_helper_that_reads_a_global_inside_a_loop_that_writes_it() {
        let source =
            "integer g = 1;\nshow(integer p) { do { llOwnerSay((string)p); ++g; } while (g < 3); }\ndefault { state_entry() { show(g); } }";
        assert_eq!(inline_helpers(source), source);
    }

    #[test]
    fn inlining_keeps_a_helper_whose_loop_calls_write_the_global_argument() {
        let source = "integer g = 1;\ninteger mutate() { ++g; return 0; }\nshow(integer p) { do { llOwnerSay((string)p); integer z = mutate(); } while (g < 3); }\ndefault { state_entry() { show(g); } }";
        assert_eq!(inline_helpers(source), source);
    }

    #[test]
    fn inlining_parenthesizes_a_substituted_cast_argument() {
        let source = "helper(string p) { llSay(0, (string)((integer)p)); }\ndefault { state_entry() { key k; helper((string)k); } }";
        let result = inline_helpers(source);
        assert!(result.contains("(integer)((string)k)"), "{result}");
    }

    #[test]
    fn literal_propagation_skips_locals_a_jump_can_skip() {
        let source = "default { state_entry() { jump use; integer x = 7; @use; llOwnerSay((string)x); } }";
        let result = local_constants(source);
        assert!(result.contains("@use;"), "{result}");
        assert!(result.contains("(string)x"), "{result}");
    }

    #[test]
    fn mixed_integer_float_folds_convert_the_integer_through_binary32() {
        let source = "default { state_entry() { llSay(0, (string)(16777217 - 16777216.0)); } }";
        let result = fold_constants(source);
        assert!(result.contains("(string)(0.0)"), "{result}");
    }

    #[test]
    fn increments_rewrite_only_delimited_integer_self_assignments() {
        let source = "integer tally_value = 0;\nfloat ratio_value = 1.5;\ndefault { state_entry() { tally_value = tally_value + 1; tally_value = 1 + tally_value; tally_value = tally_value - 1; ratio_value = ratio_value + 1; tally_value = tally_value + 1 + 2; llSay(0, (string)tally_value); } }";
        let result = rewrite_increments(source);
        assert_eq!(result.matches("++tally_value").count(), 2, "{result}");
        assert!(result.contains("--tally_value"), "{result}");
        assert!(result.contains("ratio_value = ratio_value + 1"), "{result}");
        assert!(result.contains("tally_value = tally_value + 1 + 2"), "{result}");
    }

    #[test]
    fn builtin_calls_fold_only_with_constant_arguments() {
        let source = "default { state_entry() { llSay(0, (string)llStringLength(\"abcd\")); llSay(0, llList2String([\"a\", \"b\"], 1)); llSay(0, (string)llGetListLength([1, 2, 3])); integer dynamic_value = llGetListLength(llGetListLength([])); } }";
        let result = fold_builtin_calls(source);
        assert!(!result.contains("llStringLength"), "{result}");
        assert!(result.contains("(string)4"), "{result}");
        assert!(result.contains("llSay(0, \"b\")"), "{result}");
        assert!(result.contains("(string)3"), "{result}");
        assert!(result.contains("llGetListLength(0)"), "the inner call folded: {result}");
    }

    #[test]
    fn inline_skips_a_helper_whose_global_a_caller_local_would_capture() {
        let source = "integer shared_value = 1;\nannounce_once() { llSay(0, (string)shared_value); }\ndefault { state_entry() { integer shared_value = 2; announce_once(); llSay(0, (string)shared_value); } }";
        assert_eq!(inline_helpers(source), source);
    }

    #[test]
    fn folding_folds_floats_and_vectors_and_keeps_escaped_strings() {
        let source = "default { state_entry() { float float_value = 1.5 + 2.25; vector sum_value = <1, 2, 3> + <4, 5, 6>; llSay(0, \"a\\n\" + \"b\"); llSay(0, (string)float_value); } }";
        let result = fold_constants(source);
        assert!(result.contains("= 3.75;"), "{result}");
        assert!(result.contains("= <5.0,7.0,9.0>;"), "{result}");
        assert!(result.contains("\"a\\n\" + \"b\""), "escaped strings are not folded: {result}");
    }

    #[test]
    fn folding_removes_a_false_for_loop_but_keeps_its_init() {
        let source = "integer step_counter = 0;\ndefault { state_entry() { for (step_counter = 0; 0; step_counter = step_counter + 1) { llSay(0, \"never\"); } llSay(0, \"yes\"); } }";
        let result = fold_constants(source);
        assert!(result.contains("step_counter = 0;"), "{result}");
        assert!(!result.contains("never"), "{result}");
        assert!(result.contains("\"yes\""), "{result}");
    }

    #[test]
    fn local_constants_remove_dead_assignments_and_keep_component_references() {
        let source = "default { state_entry() { integer scratch_value = 1; scratch_value = 2; ++scratch_value; llSay(0, \"hi\"); } }";
        let result = local_constants(source);
        assert!(!result.contains("scratch_value"), "{result}");
        let vector_source = "default { state_entry() { vector axis_value = <1, 2, 3>; llSay(0, (string)axis_value.x); } }";
        assert_eq!(local_constants(vector_source), vector_source);
    }

    #[test]
    fn increments_rewrite_in_a_for_header() {
        let source = "integer index_value = 0;\ndefault { state_entry() { for (index_value = 0; index_value < 3; index_value = index_value + 1) { llSay(0, \"hi\"); } } }";
        let result = rewrite_increments(source);
        assert!(result.contains("++index_value"), "{result}");
        assert!(!result.contains("; index_value = index_value + 1)"), "{result}");
    }

    #[test]
    fn builtin_folds_slice_and_upper_but_keep_out_of_range_reads() {
        let source = "default { state_entry() { llSay(0, llList2String([\"a\", \"b\"], 5)); llSay(0, (string)llList2List([1, 2, 3], 0, 1)); llSay(0, llToUpper(\"ab\")); } }";
        let result = fold_builtin_calls(source);
        assert!(result.contains("llList2String([\"a\", \"b\"], 5)"), "{result}");
        assert!(result.contains("[1,2]"), "{result}");
        assert!(result.contains("llSay(0, \"AB\")"), "{result}");
    }

    #[test]
    fn constant_globals_keep_a_declaration_read_through_an_index() {
        let source = "list items_value = [1, 2];\ndefault { state_entry() { llSay(0, (string)items_value[0]); } }";
        let result = const_globals(source);
        assert!(result.contains("list items_value = [1, 2];"), "{result}");
        assert!(result.contains("items_value[0]"), "{result}");
        let unset = "integer unset_value;\ndefault { state_entry() { llSay(0, (string)unset_value); } }";
        let folded = const_globals(unset);
        assert!(!folded.contains("unset_value"), "{folded}");
        assert!(folded.contains("(string)0"), "{folded}");
        // An unset key stays: substituting "" would turn a list entry
        // from a key into a string (llGetListEntryType can tell).
        let unset_key = "key agent_key;\ndefault { state_entry() { llSay(0, (string)llList2String([agent_key], 0)); } }";
        let folded_key = const_globals(unset_key);
        assert!(folded_key.contains("[agent_key]"), "{folded_key}");
    }

    #[test]
    fn deeply_nested_list_literals_are_not_classified_recursively() {
        let nested = "[".repeat(200) + "1" + &"]".repeat(200);
        let source = format!("list deep_value = {nested};\ndefault {{ state_entry() {{ llSay(0, (string)deep_value); }} }}");
        let result = const_globals(&source);
        assert!(result.contains("deep_value"), "too deep to classify, left alone: {result}");
    }

    #[test]
    fn constant_expansion_stops_at_the_source_limit() {
        // One long literal read thousands of times: cloning it per
        // reference before any size check would allocate gigabytes.
        // The pass must stop instead and keep the source as written.
        let literal = format!("\"{}\"", "x".repeat(32 * 1024));
        let reads = "llSay(0, big_text);".repeat(200);
        let source = format!("string big_text = {literal};\ndefault {{ state_entry() {{ {reads} }} }}");
        let result = const_globals(&source);
        assert!(
            result.contains("big_text"),
            "propagation abandoned, declaration kept: {} bytes",
            result.len()
        );
        assert!(
            result.len() <= source.len() + literal.len(),
            "no unbounded expansion: {} bytes",
            result.len()
        );
    }

    #[test]
    fn dead_initial_store_only_for_a_plain_overwrite() {
        for source in [
            "default { state_entry() { integer tally_value = 1; tally_value += 2; llSay(0, (string)tally_value); } }",
            "default { state_entry() { integer tally_value = 1; ++tally_value; llSay(0, (string)tally_value); } }",
            "default { state_entry() { integer tally_value = 1; tally_value++; llSay(0, (string)tally_value); } }",
            "default { state_entry() { integer tally_value = 1; tally_value = tally_value + 1; llSay(0, (string)tally_value); } }",
        ] {
            let result = local_constants(source);
            assert!(
                result.contains("tally_value = 1;"),
                "read-modify-write keeps the initializer: {result}"
            );
        }
        let conditional = "integer flag_value = 1;\ndefault { state_entry() { integer tally_value = 1; llSay(0, (string)((flag_value && (tally_value = 2)))); llSay(0, (string)tally_value); } }";
        assert!(
            local_constants(conditional).contains("tally_value = 1;"),
            "{}",
            local_constants(conditional)
        );
    }

    #[test]
    fn component_or_index_writes_keep_the_whole_declaration() {
        let vector_source =
            "vector axis_value = <1, 2, 3>;\ndefault { state_entry() { axis_value.x = 9.0; llSay(0, (string)axis_value); } }";
        let result = const_globals(vector_source);
        assert!(result.contains("vector axis_value = <1, 2, 3>;"), "{result}");
        assert!(result.contains("llSay(0, (string)axis_value)"), "{result}");
        let list_source = "list items_value = [1, 2];\ndefault { state_entry() { items_value[0] = 9; llSay(0, (string)items_value); } }";
        let result = const_globals(list_source);
        assert!(result.contains("items_value[0] = 9"), "{result}");
        assert!(result.contains("list items_value = [1, 2];"), "{result}");
        let local_source = "default { state_entry() { vector axis_value = <1, 2, 3>; axis_value.x = 9.0; llSay(0, (string)axis_value); } }";
        let result = local_constants(local_source);
        assert!(result.contains("vector axis_value = <1, 2, 3>;"), "{result}");
        assert!(result.contains("llSay(0, (string)axis_value)"), "{result}");
    }

    #[test]
    fn dead_local_with_a_division_by_zero_initializer_is_kept() {
        let source = "default { state_entry() { integer division_value = 1 / 0; llSay(0, \"hi\"); } }";
        let result = local_constants(source);
        assert!(result.contains("integer division_value = 1 / 0;"), "{result}");
    }

    #[test]
    fn string_length_of_non_ascii_text_is_not_folded() {
        let source = "default { state_entry() { llSay(0, (string)llStringLength(\"😀x\")); } }";
        let result = fold_builtin_calls(source);
        assert!(result.contains("llStringLength"), "{result}");
    }

    #[test]
    fn representative_passes_produce_exact_outputs() {
        assert_eq!(
            remove_defaults("integer value = 0;\ndefault { state_entry() { integer local = 0; llSay(0, (string)local); } }"),
            "integer value;\ndefault { state_entry() { integer local; llSay(0, (string)local); } }"
        );
        assert_eq!(
            remove_casts("integer count = 1;\ndefault { state_entry() { integer copy = (integer)count; llSay(0, (string)copy); } }"),
            "integer count = 1;\ndefault { state_entry() { integer copy = count; llSay(0, (string)copy); } }"
        );
        assert_eq!(
            const_globals("integer channel = 42;\ndefault { state_entry() { llSay(channel, \"hi\"); } }"),
            "\ndefault { state_entry() { llSay(42, \"hi\"); } }"
        );
        assert_eq!(
            inline_helpers("announce_it(integer chan) { llSay(chan, \"hi\"); }\ndefault { state_entry() { announce_it(0); } }"),
            "\ndefault { state_entry() { {\n llSay(0, \"hi\"); \n} } }"
        );
        assert_eq!(
            fold_constants("default { state_entry() { llSay(0, (string)(1 + 2 * 3)); } }"),
            "default { state_entry() { llSay(0, \"7\"); } }"
        );
        assert_eq!(
            local_constants("default { state_entry() { integer chan = 7; llSay(chan, \"hi\"); } }"),
            "default { state_entry() {  llSay(7, \"hi\"); } }"
        );
        assert_eq!(
            rewrite_increments("integer tally = 0;\ndefault { state_entry() { tally = tally + 1; llSay(0, (string)tally); } }"),
            "integer tally = 0;\ndefault { state_entry() { ++tally; llSay(0, (string)tally); } }"
        );
        assert_eq!(
            fold_builtin_calls("default { state_entry() { llSay(0, llList2String([\"a\", \"b\"], 1)); } }"),
            "default { state_entry() { llSay(0, \"b\"); } }"
        );
        assert_eq!(
            short_names("integer counter_value = 1;\ndefault { state_entry() { llSay(0, (string)counter_value); } }"),
            "integer a = 1;\ndefault { state_entry() { llSay(0, (string)a); } }"
        );
    }

    #[test]
    fn fold_passes_are_inert_on_unparseable_source() {
        // The closing brace of `default` is missing.
        let broken = "default { state_entry() { llSay(0, (string)(1 + 2)); llSay(0, (string)llStringLength(\"abcd\")); }";
        assert_eq!(fold_constants(broken), broken);
        assert_eq!(fold_builtin_calls(broken), broken);
    }
}
