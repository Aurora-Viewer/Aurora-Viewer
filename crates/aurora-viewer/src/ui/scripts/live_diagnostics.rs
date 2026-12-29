//! Local, advisory LSL checks. Signatures come from the editor's existing
//! region-aware catalogue; its source and attribution are in `lsl_keywords`.

use super::syntax::{self, Lex};
use std::sync::mpsc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    Unexpected(char),
    Unclosed(char),
    Arguments { name: String, expected: usize, actual: usize },
    Type { name: String, expected: String, actual: String },
    Undeclared { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Diagnostic {
    pub line: usize,
    pub column: usize,
    pub problem: Problem,
}

/// Analyse only syntax that does not require resolving macros. The
/// semantic checks are deliberately conservative: they report only what
/// the tokens prove (undeclared names, and type mismatches between
/// single-token expressions and declared types), so a quiet result never
/// claims the compiler's verdict.
fn analyse(source: &str) -> Vec<Diagnostic> {
    let lexed = syntax::lexed(source, false);
    // An unexpanded conditional or macro can change both structure and calls.
    if lexed.iter().any(|token| token.kind == Lex::Directive) {
        return Vec::new();
    }
    let code: Vec<_> = lexed.iter().filter(|t| !matches!(t.kind, Lex::Space | Lex::Comment)).collect();
    let mut diagnostics = Vec::new();
    let mut stack: Vec<(char, usize)> = Vec::new();
    let text = |index: usize| &source[code[index].bytes.clone()];
    let mut lines = vec![0];
    lines.extend(source.match_indices('\n').map(|(byte, _)| byte + 1));
    // Computing a column by rescanning the line for every finding makes a
    // long malformed line quadratic. Both offsets below are UTF-8 boundaries.
    let characters: Vec<usize> = source.char_indices().map(|(byte, _)| byte).collect();
    let location = |byte: usize, problem| {
        let line = lines.partition_point(|start| *start <= byte).saturating_sub(1);
        Diagnostic {
            line,
            column: characters.partition_point(|offset| *offset < byte) - characters.partition_point(|offset| *offset < lines[line]),
            problem,
        }
    };
    for (i, token) in code.iter().enumerate() {
        if token.kind != Lex::Punct {
            continue;
        }
        match text(i) {
            "(" | "[" | "{" => stack.push((text(i).chars().next().unwrap_or(' '), token.bytes.start)),
            ")" | "]" | "}" => {
                let close = text(i).chars().next().unwrap_or(' ');
                let open = match close {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.last().is_some_and(|(c, _)| *c == open) {
                    stack.pop();
                } else {
                    diagnostics.push(location(token.bytes.start, Problem::Unexpected(close)));
                }
            }
            _ => {}
        }
    }
    for (open, byte) in stack {
        diagnostics.push(location(byte, Problem::Unclosed(open)));
    }

    // Semantic pass. First collect what the script declares: functions
    // and event handlers (a definition is a name and parameter list
    // followed by a body block, which a call never is), states, and
    // variables (globals outside every body, locals in the enclosing
    // definition; a local counts for its whole definition, which can
    // only miss findings, never invent one). Everything is collected
    // over the whole text first, so a use before its declaration in
    // the file is not reported: the compiler's ordering rules are
    // stricter than this pass pretends.
    const TYPES: [&str; 7] = ["integer", "float", "string", "key", "vector", "rotation", "list"];
    struct Def {
        ret: Option<String>,
        params: Vec<(String, String)>,
        body: Option<(usize, usize)>,
        parens: (usize, usize),
    }
    struct Decl {
        name: String,
        ty: String,
        name_idx: usize,
        scope: Option<usize>,
        init: Option<(usize, usize)>,
    }
    // Matching delimiters once, instead of a fresh scan from every
    // call-shaped token (a long script made that quadratic).
    let close_map = |open: &str, close: &str| -> std::collections::HashMap<usize, usize> {
        let mut map = std::collections::HashMap::new();
        let mut stack: Vec<usize> = Vec::new();
        for j in 0..code.len() {
            match text(j) {
                t if t == open => stack.push(j),
                t if t == close => {
                    if let Some(open_at) = stack.pop() {
                        map.insert(open_at, j);
                    }
                }
                _ => {}
            }
        }
        map
    };
    let paren_match = close_map("(", ")");
    let brace_match = close_map("{", "}");
    let mut defs: Vec<Def> = Vec::new();
    let mut functions: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut skip_tokens: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for i in 0..code.len().saturating_sub(1) {
        if code[i].kind != Lex::Word || text(i + 1) != "(" {
            continue;
        }
        let name = text(i);
        if syntax::catalog(false).word(name) == Some(crate::lsl_keywords::Group::Control) {
            continue;
        }
        let Some(close) = paren_match.get(&(i + 1)).copied() else {
            continue;
        };
        if code.get(close + 1).is_none_or(|_| text(close + 1) != "{") {
            continue;
        }
        let ret = (i > 0 && code[i - 1].kind == Lex::Word && TYPES.contains(&text(i - 1))).then(|| text(i - 1).to_owned());
        let event = syntax::catalog(false).word(name) == Some(crate::lsl_keywords::Group::Event);
        let mut params = Vec::new();
        let mut group: Vec<usize> = Vec::new();
        let mut flush = |group: &mut Vec<usize>, params: &mut Vec<(String, String)>| {
            if group.is_empty() {
                return;
            }
            let words: Vec<usize> = group.iter().copied().filter(|&j| code[j].kind == Lex::Word).collect();
            if words.len() >= 2 && TYPES.contains(&text(words[0])) {
                skip_tokens.insert(*words.last().expect("two words"));
                params.push((text(words[0]).to_owned(), text(*words.last().expect("two words")).to_owned()));
            } else if words.len() == 1 && TYPES.contains(&text(words[0])) {
                params.push((text(words[0]).to_owned(), String::new()));
            } else {
                params.push((String::new(), String::new()));
            }
            group.clear();
        };
        let mut depth = 0usize;
        for j in (i + 2)..close {
            match text(j) {
                "(" | "[" | "<" => depth += 1,
                ")" | "]" | ">" => depth = depth.saturating_sub(1),
                "," if depth == 0 => flush(&mut group, &mut params),
                _ => group.push(j),
            }
        }
        flush(&mut group, &mut params);
        let body_close = brace_match.get(&(close + 1)).copied().unwrap_or(code.len());
        skip_tokens.insert(i);
        let index = defs.len();
        if !event && !functions.contains_key(name) {
            functions.insert(name.to_owned(), index);
        }
        defs.push(Def {
            ret,
            params,
            body: Some((close + 1, body_close)),
            parens: (i + 1, close),
        });
    }
    let mut states: std::collections::HashSet<String> = std::collections::HashSet::from(["default".to_owned()]);
    for i in 0..code.len().saturating_sub(2) {
        if text(i) == "state" && code[i + 1].kind == Lex::Word && text(i + 2) == "{" {
            states.insert(text(i + 1).to_owned());
            skip_tokens.insert(i + 1);
        }
    }
    // Bodies are disjoint and collected in file order, so the enclosing
    // definition is the last one whose body opened before `idx`.
    let enclosing_def = |idx: usize| -> Option<usize> {
        let cand = defs.partition_point(|d| d.body.is_some_and(|(open, _)| open < idx));
        if cand == 0 {
            return None;
        }
        defs[cand - 1]
            .body
            .is_some_and(|(open, close)| idx > open && idx < close)
            .then_some(cand - 1)
    };
    let mut decls: Vec<Decl> = Vec::new();
    for i in 0..code.len().saturating_sub(1) {
        if code[i].kind != Lex::Word || !TYPES.contains(&text(i)) {
            continue;
        }
        // Parameter lists are disjoint and in file order, like bodies.
        let in_params = {
            let cand = defs.partition_point(|d| d.parens.0 < i);
            cand > 0 && i > defs[cand - 1].parens.0 && i < defs[cand - 1].parens.1
        };
        if in_params {
            continue;
        }
        // No context check: a type word followed by a name is a
        // declaration (casts put `)` after the type, parameters are
        // skipped above, return types put `(` after the name below).
        let mut j = i + 1;
        loop {
            if code.get(j).is_none_or(|t| t.kind != Lex::Word) || TYPES.contains(&text(j)) {
                break;
            }
            if code.get(j + 1).is_some_and(|_| text(j + 1) == "(") {
                break; // a function definition's return type, not a variable
            }
            skip_tokens.insert(j);
            let mut k = j + 1;
            let mut init = None;
            if code.get(k).is_some_and(|_| text(k) == "=") {
                let start = k + 1;
                // A vector or rotation literal's commas are not
                // declarator separators: track `<>` when the value
                // opens with one (possibly after a cast).
                let mut angle = 0usize;
                let at = |index: usize| code.get(index).map_or("", |_| text(index));
                let track_angle = at(start) == "<"
                    || (at(start) == "("
                        && code
                            .get(start + 1)
                            .is_some_and(|t| t.kind == Lex::Word && TYPES.contains(&text(start + 1)))
                        && at(start + 2) == ")"
                        && at(start + 3) == "<");
                let mut depth = 0usize;
                let mut m = start;
                while m < code.len() {
                    match text(m) {
                        "<" if track_angle => angle += 1,
                        ">" if track_angle => angle = angle.saturating_sub(1),
                        "(" | "[" | "{" => depth += 1,
                        ")" | "]" | "}" if depth == 0 => break,
                        ")" | "]" | "}" => depth -= 1,
                        "," | ";" if depth == 0 && angle == 0 => break,
                        _ => {}
                    }
                    m += 1;
                }
                init = Some((start, m));
                k = m;
            }
            decls.push(Decl {
                name: text(j).to_owned(),
                ty: text(i).to_owned(),
                name_idx: j,
                scope: enclosing_def(j),
                init,
            });
            if code.get(k).is_some_and(|_| text(k) == ",") {
                j = k + 1;
                continue;
            }
            break;
        }
    }

    // Declared types by scope, first declaration wins: the lookups
    // below run for nearly every word token, so they are hash maps,
    // not scans over every declaration in the script.
    let mut global_types: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut scoped_types: std::collections::HashMap<(usize, &str), &str> = std::collections::HashMap::new();
    for decl in &decls {
        match decl.scope {
            Some(scope) => {
                scoped_types.entry((scope, decl.name.as_str())).or_insert(decl.ty.as_str());
            }
            None => {
                global_types.entry(decl.name.as_str()).or_insert(decl.ty.as_str());
            }
        }
    }
    // The type a name has at a token: the enclosing definition's
    // parameters and locals, else the globals, else a built-in constant.
    let var_type_at = |idx: usize, name: &str| -> Option<String> {
        if let Some(scope) = enclosing_def(idx) {
            if let Some((ty, _)) = defs[scope].params.iter().find(|(_, n)| n == name)
                && !ty.is_empty()
            {
                return Some(ty.clone());
            }
            if let Some(ty) = scoped_types.get(&(scope, name)) {
                return Some((*ty).to_owned());
            }
        }
        if let Some(ty) = global_types.get(name) {
            return Some((*ty).to_owned());
        }
        if syntax::catalog(false).word(name) == Some(crate::lsl_keywords::Group::Constant)
            && let Some(entry) = super::reference::get(name, false)
            && TYPES.contains(&entry.data_type.as_str())
        {
            return Some(entry.data_type.clone());
        }
        None
    };
    // The certain type of an expression slice: a cast, a signed or plain
    // literal, or a name of known type. Anything else is None.
    let expr_type = |range: (usize, usize), at: usize| -> Option<String> {
        let toks: Vec<usize> = (range.0..range.1).filter(|&j| j < code.len()).collect();
        let literal = |j: usize| -> String {
            let lit = text(j);
            if lit.starts_with('"') {
                "string".to_owned()
            } else if !lit.starts_with("0x") && !lit.starts_with("0X") && lit.contains(['.', 'e', 'E']) {
                "float".to_owned()
            } else {
                "integer".to_owned()
            }
        };
        match toks.len() {
            1 => {
                let j = toks[0];
                match code[j].kind {
                    Lex::Atom => Some(literal(j)),
                    Lex::Word => var_type_at(at, text(j)),
                    _ => None,
                }
            }
            2 if matches!(text(toks[0]), "-" | "+") && code[toks[1]].kind == Lex::Atom => Some(literal(toks[1])),
            _ if toks.len() >= 3
                && text(toks[0]) == "("
                && code[toks[1]].kind == Lex::Word
                && TYPES.contains(&text(toks[1]))
                && text(toks[2]) == ")" =>
            {
                Some(text(toks[1]).to_owned())
            }
            _ => None,
        }
    };
    // Integer widens to float; key comparisons are skipped (the
    // catalogue types the key constants as strings).
    let compatible = |expected: &str, actual: &str| {
        expected == actual || (actual == "integer" && expected == "float") || expected == "key" || actual == "key"
    };
    let slice_until_semicolon = |from: usize| -> (usize, usize) {
        let mut depth = 0usize;
        let mut m = from;
        while m < code.len() {
            match text(m) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" if depth == 0 => break,
                ")" | "]" | "}" => depth -= 1,
                ";" if depth == 0 => break,
                _ => {}
            }
            m += 1;
        }
        (from, m)
    };

    // Declaration initializers and plain assignments.
    for decl in &decls {
        if let Some(range) = decl.init
            && let Some(actual) = expr_type(range, decl.name_idx)
            && !compatible(&decl.ty, &actual)
            && range.0 < code.len()
        {
            diagnostics.push(location(
                code[range.0].bytes.start,
                Problem::Type {
                    name: decl.name.clone(),
                    expected: decl.ty.clone(),
                    actual,
                },
            ));
        }
    }
    for i in 0..code.len().saturating_sub(1) {
        if code[i].kind != Lex::Word || skip_tokens.contains(&i) || text(i + 1) != "=" {
            continue;
        }
        if code.get(i + 2).is_some_and(|_| text(i + 2) == "=") {
            continue; // ==
        }
        let name = text(i);
        if syntax::catalog(false).word(name).is_some() || TYPES.contains(&name) {
            continue;
        }
        let Some(expected) = var_type_at(i, name) else { continue };
        let range = slice_until_semicolon(i + 2);
        if let Some(actual) = expr_type(range, i)
            && !compatible(&expected, &actual)
            && range.0 < code.len()
        {
            diagnostics.push(location(
                code[range.0].bytes.start,
                Problem::Type {
                    name: name.to_owned(),
                    expected,
                    actual,
                },
            ));
        }
    }
    // Returns against the enclosing definition's declared type.
    for i in 0..code.len() {
        if code[i].kind != Lex::Word || text(i) != "return" {
            continue;
        }
        let Some(scope) = enclosing_def(i) else { continue };
        let Some(expected) = defs[scope].ret.clone() else { continue };
        let range = slice_until_semicolon(i + 1);
        if range.0 >= range.1 {
            diagnostics.push(location(
                code[i].bytes.start,
                Problem::Type {
                    name: "return".to_owned(),
                    expected,
                    actual: "void".to_owned(),
                },
            ));
        } else if let Some(actual) = expr_type(range, i)
            && !compatible(&expected, &actual)
        {
            diagnostics.push(location(
                code[range.0].bytes.start,
                Problem::Type {
                    name: "return".to_owned(),
                    expected,
                    actual,
                },
            ));
        }
    }
    // Labels are function-scoped names of their own: `@name;` defines
    // one and `jump name;` targets it. Collect the definitions first.
    let labels: std::collections::HashSet<&str> = (0..code.len().saturating_sub(1))
        .filter(|&i| text(i) == "@" && code[i + 1].kind == Lex::Word)
        .map(|i| text(i + 1))
        .collect();
    // Undeclared names: values, calls and state transitions.
    for i in 0..code.len() {
        if code[i].kind != Lex::Word || skip_tokens.contains(&i) {
            continue;
        }
        let name = text(i);
        if syntax::catalog(false).word(name).is_some() || TYPES.contains(&name) || name == "default" {
            continue;
        }
        if i > 0 && text(i - 1) == "state" {
            if !states.contains(name) {
                diagnostics.push(location(code[i].bytes.start, Problem::Undeclared { name: name.to_owned() }));
            }
            continue;
        }
        // A component is not a name (`v.x`, `r.s`), and neither is a
        // label definition; a jump target is checked against the labels.
        if i > 0 && matches!(text(i - 1), "." | "@") {
            continue;
        }
        if i > 0 && text(i - 1) == "jump" {
            if !labels.contains(name) {
                diagnostics.push(location(code[i].bytes.start, Problem::Undeclared { name: name.to_owned() }));
            }
            continue;
        }
        if i > 0 && code[i - 1].kind == Lex::Word && TYPES.contains(&text(i - 1)) {
            continue; // a declaration or parameter name the scans missed
        }
        if code.get(i + 1).is_some_and(|_| text(i + 1) == "(") {
            if !functions.contains_key(name) {
                diagnostics.push(location(code[i].bytes.start, Problem::Undeclared { name: name.to_owned() }));
            }
            continue;
        }
        if var_type_at(i, name).is_none() {
            diagnostics.push(location(code[i].bytes.start, Problem::Undeclared { name: name.to_owned() }));
        }
    }

    for i in 0..code.len().saturating_sub(1) {
        if code[i].kind != Lex::Word || text(i + 1) != "(" {
            continue;
        }
        let name = text(i);
        // The declared parameters of a user function, or the catalogue
        // signature of a built-in: both give an arity and parameter types.
        let (expected, param_types, builtin): (usize, Vec<String>, bool) = if let Some(def_idx) = functions.get(name).copied() {
            let params = &defs[def_idx].params;
            (params.len(), params.iter().map(|(ty, _)| ty.clone()).collect(), false)
        } else if syntax::catalog(false).word(name) == Some(crate::lsl_keywords::Group::Function) {
            let Some(entry) = super::reference::get(name, false) else {
                continue;
            };
            let Some((_, signature)) = entry.signature.split_once('(') else {
                continue;
            };
            let Some((signature, _)) = signature.split_once(')') else {
                continue;
            };
            if signature.trim().is_empty() {
                (0, Vec::new(), true)
            } else {
                let types: Vec<String> = signature
                    .split(',')
                    .map(|param| param.split_whitespace().next().unwrap_or("").to_owned())
                    .collect();
                (types.len(), types, true)
            }
        } else {
            continue;
        };
        let mut depth = 0usize;
        let mut count = 0usize;
        let mut has_argument = false;
        let mut uncertain = false;
        let mut complete = false;
        let mut starts = vec![i + 2];
        let mut ends = Vec::new();
        for j in i + 2..code.len().min(i + 1024) {
            match text(j) {
                "(" | "[" | "{" => {
                    depth += 1;
                    has_argument = true;
                }
                ")" if depth == 0 => {
                    complete = true;
                    ends.push(j);
                    break;
                }
                ")" | "]" | "}" if depth > 0 => depth -= 1,
                "]" | "}" => {
                    uncertain = true;
                    break;
                }
                "," if depth == 0 => {
                    ends.push(j);
                    starts.push(j + 1);
                    count += 1;
                    if !has_argument {
                        uncertain = true;
                    }
                    has_argument = false;
                }
                "<" | ">" => uncertain = true,
                _ => has_argument = true,
            }
        }
        if has_argument {
            count += 1;
        } else if count > 0 {
            uncertain = true;
        }
        if complete && !uncertain && count != expected {
            diagnostics.push(location(
                code[i].bytes.start,
                Problem::Arguments {
                    name: name.to_owned(),
                    expected,
                    actual: count,
                },
            ));
        }
        if complete && !uncertain && count == expected && count > 0 {
            for ((start, end), want) in starts.into_iter().zip(ends).zip(param_types.iter()) {
                if want.is_empty() || start >= code.len() {
                    continue;
                }
                if builtin {
                    if end != start + 1 || code[start].kind != Lex::Atom {
                        continue;
                    }
                    let literal = text(start);
                    let actual = if literal.starts_with('"') {
                        "string"
                    } else if !literal.starts_with("0x") && !literal.starts_with("0X") && literal.contains(['.', 'e', 'E']) {
                        "float"
                    } else {
                        "integer"
                    };
                    // Scalar literals cannot implicitly become compound values.
                    if matches!(want.as_str(), "vector" | "rotation" | "list") {
                        diagnostics.push(location(
                            code[start].bytes.start,
                            Problem::Type {
                                name: name.to_owned(),
                                expected: want.clone(),
                                actual: actual.to_owned(),
                            },
                        ));
                    }
                } else if let Some(actual) = expr_type((start, end), i)
                    && !compatible(want, &actual)
                {
                    diagnostics.push(location(
                        code[start].bytes.start,
                        Problem::Type {
                            name: name.to_owned(),
                            expected: want.clone(),
                            actual,
                        },
                    ));
                }
            }
        }
    }
    diagnostics.sort_by_key(|d| (d.line, d.column));
    diagnostics
}

struct Job {
    serial: u64,
    source: String,
    generation: u64,
}
struct ResultSet {
    serial: u64,
    generation: u64,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Default)]
pub(super) struct State {
    tx: Option<mpsc::SyncSender<Job>>,
    rx: Option<mpsc::Receiver<ResultSet>>,
    source: String,
    lua: bool,
    processed: bool,
    generation: u64,
    serial: u64,
    changed: Option<std::time::Instant>,
    pub diagnostics: Vec<Diagnostic>,
}

impl State {
    pub fn matches(&self, source: &str, lua: bool, processed: bool) -> bool {
        self.source == source && self.lua == lua && self.processed == processed && self.generation == crate::lsl_keywords::generation()
    }

    pub fn update(&mut self, source: &str, lua: bool, processed: bool, ctx: &egui::Context) {
        let generation = crate::lsl_keywords::generation();
        if self.source != source || self.lua != lua || self.processed != processed || self.generation != generation {
            self.source = source.to_owned();
            self.lua = lua;
            self.processed = processed;
            self.generation = generation;
            self.serial = self.serial.wrapping_add(1);
            self.diagnostics.clear();
            self.changed = (!lua).then(std::time::Instant::now);
        }
        if let Some(rx) = &self.rx {
            while let Ok(result) = rx.try_recv() {
                if result.serial == self.serial && result.generation == self.generation && !self.lua {
                    self.diagnostics = result.diagnostics;
                }
            }
        }
        if let Some(changed) = self.changed {
            let delay = std::time::Duration::from_millis(300);
            if changed.elapsed() < delay {
                ctx.request_repaint_after(delay.saturating_sub(changed.elapsed()));
                return;
            }
            if self.tx.is_none() {
                // One queued job at most: while an analysis runs, newer
                // edits wait in `changed`, not as full copies in a queue.
                let (tx, jobs) = mpsc::sync_channel::<Job>(1);
                let (results, rx) = mpsc::channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    while let Ok(mut job) = jobs.recv() {
                        while let Ok(newer) = jobs.try_recv() {
                            job = newer;
                        }
                        let diagnostics = analyse(&job.source);
                        if results
                            .send(ResultSet {
                                serial: job.serial,
                                generation: job.generation,
                                diagnostics,
                            })
                            .is_err()
                        {
                            break;
                        }
                        ctx.request_repaint();
                    }
                });
                self.tx = Some(tx);
                self.rx = Some(rx);
            }
            let job = Job {
                serial: self.serial,
                source: self.source.clone(),
                generation,
            };
            let sent = match self.tx.as_ref() {
                Some(tx) => tx.try_send(job),
                None => Err(mpsc::TrySendError::Disconnected(job)),
            };
            match sent {
                Ok(()) => self.changed = None,
                Err(mpsc::TrySendError::Full(_)) => {
                    // The worker is busy with (or queued behind) an older
                    // text: retry this newest one on a following frame.
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.tx = None;
                    self.rx = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_live_diagnostics_ignore_strings_comments_and_directives() {
        assert!(analyse("default { state_entry() { llSay(0, \"[}\"); // }\n } }").is_empty());
        assert!(analyse("#define CALL(x) x\ndefault { llSay(1); }").is_empty());
    }

    #[test]
    fn script_live_diagnostics_report_known_calls_and_brackets() {
        let found = analyse("default {\n state_entry() { llSay(0); }\n}");
        assert!(
            found
                .iter()
                .any(|d| d.line == 1 && matches!(&d.problem, Problem::Arguments { name, expected: 2, actual: 1 } if name == "llSay"))
        );
        assert!(
            analyse("default {\n state_entry() { }")
                .iter()
                .any(|d| matches!(d.problem, Problem::Unclosed('{')))
        );
        assert!(
            analyse("default { ] }")
                .iter()
                .any(|d| matches!(d.problem, Problem::Unexpected(']')))
        );
        let unicode = analyse("// café\n  llSay(0);");
        assert!(
            unicode
                .iter()
                .any(|d| d.line == 1 && d.column == 2 && matches!(d.problem, Problem::Arguments { .. }))
        );
    }

    #[test]
    fn script_live_diagnostics_skip_ambiguous_vectors_and_incomplete_calls() {
        assert!(analyse("default { state_entry() { llSay(0, (string)<1, 2, 3>); } }").is_empty());
        assert!(
            !analyse("default { state_entry() { llSay(0,")
                .iter()
                .any(|d| matches!(d.problem, Problem::Arguments { .. }))
        );
    }

    #[test]
    fn script_live_diagnostics_check_certain_literal_types() {
        let errors = analyse("default { state_entry() { llSetColor(123, 0); } }");
        assert!(errors.iter().any(|d| matches!(&d.problem, Problem::Type { name, expected, actual } if name == "llSetColor" && expected == "vector" && actual == "integer")));
        assert!(analyse("default { state_entry() { llSetColor(<1, 0, 0>, 0); llSetTimerEvent(1); } }").is_empty());
    }

    #[test]
    fn script_live_diagnostics_report_undeclared_names() {
        let found = analyse("default { state_entry() { llSay(0, missing); } }");
        assert!(
            found
                .iter()
                .any(|d| matches!(&d.problem, Problem::Undeclared { name } if name == "missing"))
        );
        let found = analyse("default { state_entry() { nosuch(1); } }");
        assert!(
            found
                .iter()
                .any(|d| matches!(&d.problem, Problem::Undeclared { name } if name == "nosuch"))
        );
        // A local of another function is not visible here.
        let found = analyse("integer f() { integer x = 1; return x; } integer g() { return x; }");
        assert!(
            found
                .iter()
                .any(|d| matches!(&d.problem, Problem::Undeclared { name } if name == "x"))
        );
        // Declared globals, locals, parameters and state names are fine.
        assert!(analyse("integer g; string greet(string n) { return n; } default { state other { } state_entry() { integer local = g; llSay(0, greet((string)local)); state other; } touch_start(integer num) { llSay(0, (string)num); } }").is_empty());
        assert!(analyse("default { state_entry() { for (integer i = 0; i < 3; ++i) { llSay(0, (string)i); } } }").is_empty());
        // Components and labels are not variable names.
        assert!(analyse("default { state_entry() { vector v = <1.0, 2.0, 3.0>; float f = v.x; jump skip_here; f = 2.0; @skip_here; llSay(0, (string)f); } }").is_empty());
        let found = analyse("default { state_entry() { jump nowhere; } }");
        assert!(
            found
                .iter()
                .any(|d| matches!(&d.problem, Problem::Undeclared { name } if name == "nowhere"))
        );
    }

    #[test]
    fn script_live_diagnostics_check_declared_variable_types() {
        assert!(analyse("default { state_entry() { integer x = \"s\"; } }").iter().any(
            |d| matches!(&d.problem, Problem::Type { name, expected, actual } if name == "x" && expected == "integer" && actual == "string")
        ));
        assert!(analyse("default { state_entry() { string s; s = 1.5; } }").iter().any(
            |d| matches!(&d.problem, Problem::Type { name, expected, actual } if name == "s" && expected == "string" && actual == "float")
        ));
        assert!(analyse("integer x; string s; default { state_entry() { x = s; } }").iter().any(
            |d| matches!(&d.problem, Problem::Type { name, expected, actual } if name == "x" && expected == "integer" && actual == "string")
        ));
        // Integer widens to float; a cast settles the type.
        assert!(analyse("default { state_entry() { float f = 1; integer x = (integer)1.5; f = x; } }").is_empty());
    }

    #[test]
    fn script_live_diagnostics_check_user_functions_and_returns() {
        assert!(analyse("string greet(string n) { return n; } default { state_entry() { greet(1); } }")
            .iter()
            .any(|d| matches!(&d.problem, Problem::Type { name, expected, actual } if name == "greet" && expected == "string" && actual == "integer")));
        assert!(
            analyse("greet(string n) { } default { state_entry() { greet(); } }")
                .iter()
                .any(|d| matches!(&d.problem, Problem::Arguments { name, expected: 1, actual: 0 } if name == "greet"))
        );
        assert!(
            analyse("integer f() { return \"s\"; }")
                .iter()
                .any(|d| matches!(&d.problem, Problem::Type { expected, actual, .. } if expected == "integer" && actual == "string"))
        );
        assert!(
            analyse("integer f() { return; }")
                .iter()
                .any(|d| matches!(&d.problem, Problem::Type { expected, actual, .. } if expected == "integer" && actual == "void"))
        );
        assert!(analyse("integer f() { return 1; } default { state_entry() { llSay(0, (string)f()); } }").is_empty());
    }

    #[test]
    fn script_live_diagnostics_ignore_results_for_older_text() {
        let (tx, rx) = mpsc::channel();
        let generation = crate::lsl_keywords::generation();
        let mut state = State {
            rx: Some(rx),
            source: "new".to_owned(),
            generation,
            serial: 2,
            ..Default::default()
        };
        let diagnostic = Diagnostic {
            line: 0,
            column: 0,
            problem: Problem::Unclosed('{'),
        };
        tx.send(ResultSet {
            serial: 1,
            generation,
            diagnostics: vec![diagnostic.clone()],
        })
        .unwrap();
        state.update("new", false, false, &egui::Context::default());
        assert!(state.diagnostics.is_empty());
        tx.send(ResultSet {
            serial: 2,
            generation,
            diagnostics: vec![diagnostic.clone()],
        })
        .unwrap();
        state.update("new", false, false, &egui::Context::default());
        assert_eq!(state.diagnostics, vec![diagnostic]);
        state.update("new", true, false, &egui::Context::default());
        assert!(state.diagnostics.is_empty());
    }
}
