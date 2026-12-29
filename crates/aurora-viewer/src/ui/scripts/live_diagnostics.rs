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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Diagnostic {
    pub line: usize,
    pub column: usize,
    pub problem: Problem,
}

/// Analyse only syntax that does not require resolving macros or types.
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

    for i in 0..code.len().saturating_sub(1) {
        if code[i].kind != Lex::Word || text(i + 1) != "(" {
            continue;
        }
        let name = text(i);
        if syntax::catalog(false).word(name) != Some(crate::lsl_keywords::Group::Function) {
            continue;
        }
        let Some(entry) = super::reference::get(name, false) else {
            continue;
        };
        let Some((_, signature)) = entry.signature.split_once('(') else {
            continue;
        };
        let Some((signature, _)) = signature.split_once(')') else {
            continue;
        };
        let expected = if signature.trim().is_empty() {
            0
        } else {
            signature.split(',').count()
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
            for ((start, end), parameter) in starts.into_iter().zip(ends).zip(signature.split(',')) {
                if end != start + 1 || code[start].kind != Lex::Atom {
                    continue;
                }
                let want = parameter.split_whitespace().next().unwrap_or("");
                let literal = text(start);
                let actual = if literal.starts_with('"') {
                    "string"
                } else if !literal.starts_with("0x") && !literal.starts_with("0X") && literal.contains(['.', 'e', 'E']) {
                    "float"
                } else {
                    "integer"
                };
                // Scalar literals cannot implicitly become compound values.
                if matches!(want, "vector" | "rotation" | "list") {
                    diagnostics.push(location(
                        code[start].bytes.start,
                        Problem::Type {
                            name: name.to_owned(),
                            expected: want.to_owned(),
                            actual: actual.to_owned(),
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
    tx: Option<mpsc::Sender<Job>>,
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
                let (tx, jobs) = mpsc::channel::<Job>();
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
            if self.tx.as_ref().is_some_and(|tx| {
                tx.send(Job {
                    serial: self.serial,
                    source: self.source.clone(),
                    generation,
                })
                .is_err()
            }) {
                self.tx = None;
                self.rx = None;
            } else {
                self.changed = None;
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
