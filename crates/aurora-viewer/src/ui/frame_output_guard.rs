//! Guard of the headless interface tests (AGENTS.md, section 5): the sources
//! are read by a test, which fails when the output of an egui frame is
//! dropped with its textures unapplied.
//!
//! A context's first frame carries the font atlas in
//! `FullOutput::textures_delta`, and epaint's `TexturesDelta` panics under
//! debug assertions when it is dropped with deltas left. The merge queue
//! builds the tests with them (the `ci` profile), a PC without (`dev`): such
//! a test is green in `check.ps1` and red in the queue (six of them on
//! 2026-11-28). A test has no renderer to give the textures to: it hands the
//! output to `crate::ui::login::test_output` (or `headless_output` of
//! `ui/inventory.rs`), or clears `output.textures_delta` itself.
//!
//! The scan is simple on purpose. Comments and literals set aside, a
//! `.run_ui(…)` call is refused when:
//!
//! - it is bound to `_` (`let _ = ctx.run_ui(…)`);
//! - it is a statement of its own (`ctx.run_ui(…);`);
//! - something other than `.textures_delta` is read from it at once
//!   (`ctx.run_ui(…).shapes`), which drops the rest;
//! - it is bound to a name whose `.textures_delta` the rest of its block
//!   neither reads nor hands on with the whole output.
//!
//! An argument (`test_output(ctx.run_ui(…))`), the value of a block or of a
//! closure and an assignment to a place declared elsewhere are left alone:
//! what receives the output answers for it. A call that is right for a
//! reason the scan cannot see carries a marker comment,
//! `// frame-guard: the reason`, on one of its statement's lines up to the
//! call or alone on the line above; a marker on a call the scan accepts
//! fails the test too.

use std::path::{Path, PathBuf};

const CALL: &[u8] = b".run_ui(";
const MARKER: &str = "// frame-guard:";

/// `source` with its comments and its string and character literals made
/// spaces, byte for byte: what is left is code, at the same offsets.
fn code(source: &str) -> Vec<u8> {
    let src = source.as_bytes();
    let mut out = src.to_vec();
    let mut at = 0;
    while at < src.len() {
        let end = if src[at..].starts_with(b"//") {
            src[at..].iter().position(|byte| *byte == b'\n').map_or(src.len(), |n| at + n)
        } else if src[at..].starts_with(b"/*") {
            block_comment_end(src, at)
        } else if let Some(end) = string_end(src, at).or_else(|| char_end(src, at)) {
            end
        } else {
            at += 1;
            continue;
        };
        for byte in &mut out[at..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        at = end;
    }
    out
}

/// Past the block comment opened at `at`; they nest.
fn block_comment_end(src: &[u8], at: usize) -> usize {
    let (mut depth, mut end) = (1, at + 2);
    while end < src.len() && depth > 0 {
        if src[end..].starts_with(b"/*") {
            depth += 1;
            end += 2;
        } else if src[end..].starts_with(b"*/") {
            depth -= 1;
            end += 2;
        } else {
            end += 1;
        }
    }
    end
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Past the string literal that starts at `at`, if one does: plain, byte or
/// C, raw with its hashes.
fn string_end(src: &[u8], at: usize) -> Option<usize> {
    let mut quote = at;
    if matches!(src[at], b'b' | b'c' | b'r') {
        if at > 0 && word(src[at - 1]) {
            return None;
        }
        quote += usize::from(matches!(src[at], b'b' | b'c'));
    }
    let raw = src.get(quote) == Some(&b'r');
    let mut hashes = 0;
    if raw {
        quote += 1;
        while src.get(quote) == Some(&b'#') {
            hashes += 1;
            quote += 1;
        }
    }
    if src.get(quote) != Some(&b'"') {
        return None;
    }
    let mut end = quote + 1;
    while end < src.len() {
        if !raw && src[end] == b'\\' {
            end += 2;
        } else if src[end] == b'"' && src[end + 1..].iter().take(hashes).filter(|byte| **byte == b'#').count() == hashes {
            return Some(end + 1 + hashes);
        } else {
            end += 1;
        }
    }
    Some(src.len())
}

/// Past the character literal that starts at `at`, if one does (a lifetime
/// has no closing quote).
fn char_end(src: &[u8], at: usize) -> Option<usize> {
    if src[at] != b'\'' {
        return None;
    }
    let first = *src.get(at + 1)?;
    if first == b'\\' {
        let close = src.get(at + 3..)?.iter().position(|byte| *byte == b'\'')?;
        return Some(at + 3 + close + 1);
    }
    // one character, of one to four bytes
    let width = match first {
        0xF0.. => 4,
        0xE0.. => 3,
        0xC0.. => 2,
        _ => 1,
    };
    (src.get(at + 1 + width) == Some(&b'\'')).then_some(at + width + 2)
}

/// The bracket that closes the one at `open`.
fn closer(code: &[u8], open: usize) -> usize {
    let mut depth = 0;
    for (at, byte) in code.iter().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    code.len().saturating_sub(1)
}

/// The bracket that opens the one closed at `close`.
fn opener(code: &[u8], close: usize) -> usize {
    let mut depth = 0;
    for at in (0..=close).rev() {
        match code[at] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    0
}

/// Where the block holding `from` ends: its closing brace.
fn block_end(code: &[u8], from: usize) -> usize {
    let mut depth = 0;
    for (at, byte) in code.iter().enumerate().skip(from) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return at;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    code.len()
}

fn before_spaces(code: &[u8], mut at: usize) -> usize {
    while at > 0 && code[at - 1].is_ascii_whitespace() {
        at -= 1;
    }
    at
}

fn after_spaces(code: &[u8], mut at: usize) -> usize {
    while at < code.len() && code[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

/// Where the receiver of the method called at `dot` starts: a chain of
/// names, paths, calls and indexes joined by dots (`self.ctx`, `ui.ctx()`),
/// a line break before a dot included.
fn receiver_start(code: &[u8], dot: usize) -> usize {
    let mut start = dot;
    loop {
        let end = before_spaces(code, start);
        let mut at = end;
        loop {
            if at > 0 && (word(code[at - 1]) || code[at - 1] == b':') {
                at -= 1;
            } else if at > 0 && matches!(code[at - 1], b')' | b']') {
                at = opener(code, at - 1);
            } else {
                break;
            }
        }
        if at == end {
            return start;
        }
        start = at;
        let previous = before_spaces(code, start);
        if previous > 0 && code[previous - 1] == b'.' {
            start = previous - 1;
        } else {
            return start;
        }
    }
}

/// The name a `let` binds on the left of its `=`, the statement's text up
/// to there: None when it is no `let`, or one that takes the value apart.
fn bound_name(statement: &[u8]) -> Option<&[u8]> {
    let text = &statement[after_spaces(statement, 0)..];
    let text = text.strip_prefix(b"let")?;
    if text.first().is_some_and(|byte| word(*byte)) {
        return None;
    }
    let mut text = &text[after_spaces(text, 0)..];
    if let Some(rest) = text.strip_prefix(b"mut")
        && rest.first().is_some_and(u8::is_ascii_whitespace)
    {
        text = &rest[after_spaces(rest, 0)..];
    }
    let end = text.iter().position(|byte| !word(*byte)).unwrap_or(text.len());
    (end > 0).then_some(&text[..end])
}

/// The rest of the block reads `name`'s textures, or hands `name` on whole
/// (an argument, the block's value, a field of something else).
fn answered_for(rest: &[u8], name: &[u8]) -> bool {
    let mut from = 0;
    while let Some(found) = rest[from..].windows(name.len()).position(|window| window == name) {
        let at = from + found;
        let end = at + name.len();
        from = end;
        if (at > 0 && word(rest[at - 1])) || rest.get(end).is_some_and(|byte| word(*byte)) {
            continue;
        }
        let next = after_spaces(rest, end);
        match rest.get(next) {
            Some(b'.') => {
                let field = after_spaces(rest, next + 1);
                if rest[field..].starts_with(b"textures_delta") {
                    return true;
                }
            }
            // given another value: the one it held is dropped there
            Some(b'=') if rest.get(next + 1) != Some(&b'=') => {}
            _ => return true,
        }
    }
    false
}

/// Why the frame run at `dot` drops its textures, when it does.
fn refusal(code: &[u8], dot: usize) -> Option<String> {
    let end = closer(code, dot + CALL.len() - 1);
    let after = after_spaces(code, end + 1);
    if code.get(after) == Some(&b'.') {
        let field = after_spaces(code, after + 1);
        return (!code[field..].starts_with(b"textures_delta"))
            .then(|| "something other than its textures is read from the output, and the rest is dropped".to_owned());
    }
    let start = receiver_start(code, dot);
    let before = before_spaces(code, start);
    match before.checked_sub(1).map(|at| code[at]) {
        // a statement of its own unless it is its block's value
        None | Some(b';' | b'{' | b'}') => {
            (code.get(after) == Some(&b';')).then(|| "the output is dropped as a statement of its own".to_owned())
        }
        Some(b'=') if before >= 2 && !b"=!<>+-*/%&|^".contains(&code[before - 2]) => {
            let statement = code[..before - 1]
                .iter()
                .rposition(|byte| matches!(byte, b';' | b'{' | b'}'))
                .map_or(0, |at| at + 1);
            let name = bound_name(&code[statement..before - 1])?;
            if name == b"_" {
                return Some("the output is bound to `_` and dropped".to_owned());
            }
            (!answered_for(&code[end + 1..block_end(code, end + 1)], name)).then(|| {
                format!(
                    "the output is bound to `{}`, whose textures the rest of its block neither clears nor hands on",
                    String::from_utf8_lossy(name)
                )
            })
        }
        // an argument, a closure's value, a match arm: its receiver's
        _ => None,
    }
}

#[derive(Default)]
struct Report {
    /// The frames run in the file.
    calls: usize,
    /// Line and reason of each one refused.
    refused: Vec<(usize, String)>,
    /// Lines of the markers on a call the scan accepts.
    stale: Vec<usize>,
}

fn line_of(source: &[u8], at: usize) -> usize {
    source[..at].iter().filter(|byte| **byte == b'\n').count()
}

fn scan(source: &str) -> Report {
    let mut report = Report::default();
    let code = code(source);
    let lines: Vec<&str> = source.lines().collect();
    let mut from = 0;
    while let Some(found) = code[from..].windows(CALL.len()).position(|window| window == CALL) {
        let dot = from + found;
        from = dot + CALL.len();
        report.calls += 1;
        // from the statement's first line, or the one above, to the call's
        let start = receiver_start(&code, dot);
        let statement = code[..start]
            .iter()
            .rposition(|byte| matches!(byte, b';' | b'{' | b'}'))
            .map_or(0, |at| after_spaces(&code, at + 1));
        let (first, last) = (line_of(&code, statement.min(start)), line_of(&code, dot));
        let marked = (first.saturating_sub(1)..=last).any(|line| lines.get(line).is_some_and(|text| text.contains(MARKER)));
        match (refusal(&code, dot), marked) {
            (Some(why), false) => report.refused.push((last + 1, why)),
            (None, true) => report.stale.push(last + 1),
            _ => {}
        }
    }
    report
}

fn sources(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        if path.file_name().is_some_and(|name| name == "target") {
            return;
        }
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
            .expect("a source directory can be read")
            .map(|entry| entry.expect("a directory entry").path())
            .collect();
        entries.sort();
        entries.iter().for_each(|entry| sources(entry, out));
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        out.push(path.to_owned());
    }
}

#[test]
fn no_frame_output_is_dropped_with_its_textures() {
    let package = crate::test_paths::package_dir();
    let crates = package.parent().expect("the crates folder");
    let mut files = Vec::new();
    sources(crates, &mut files);
    let (mut calls, mut refused, mut stale) = (0, Vec::new(), Vec::new());
    for path in &files {
        // a file that is not text runs no frame
        let Ok(source) = std::fs::read_to_string(path) else { continue };
        if !source.contains(".run_ui(") {
            continue;
        }
        let file = path
            .strip_prefix(crates)
            .expect("under crates")
            .to_string_lossy()
            .replace('\\', "/");
        let report = scan(&source);
        calls += report.calls;
        refused.extend(
            report
                .refused
                .into_iter()
                .map(|(line, why)| format!("  crates/{file}:{line}: {why}")),
        );
        stale.extend(report.stale.into_iter().map(|line| format!("  crates/{file}:{line}")));
    }
    assert!(
        calls > 100,
        "only {calls} frames found under {}: the scan lost its sources",
        crates.display()
    );
    assert!(
        refused.is_empty(),
        "a frame's output is dropped with its textures unapplied. epaint panics on that under debug assertions, which the \
         merge queue's tests have (the `ci` profile) and a PC's do not (`dev`): green here, red in the queue.\n{}\n\
         Hand the output to `crate::ui::login::test_output(ctx.run_ui(…))`, or clear `output.textures_delta` in the same \
         block. If the call is right for a reason the scan cannot see, end its line with `{MARKER} the reason` \
         (ui/frame_output_guard.rs).",
        refused.join("\n")
    );
    assert!(
        stale.is_empty(),
        "`{MARKER}` on a frame the scan accepts: remove the marker\n{}",
        stale.join("\n")
    );
}

fn refused(source: &str) -> Vec<String> {
    scan(source).refused.into_iter().map(|(_, why)| why).collect()
}

#[test]
fn the_scan_refuses_an_output_dropped_with_its_textures() {
    for (source, why) in [
        ("fn t() { let _ = ctx.run_ui(input, |ui| { show(ui); }); }", "bound to `_`"),
        ("fn t() { ctx.run_ui(input, |ui| show(ui)); }", "statement of its own"),
        ("fn t() {\n    self.ctx\n        .run_ui(input, |_| {});\n}", "statement of its own"),
        (
            "fn t() { let shapes = ctx.run_ui(input, |_| {}).shapes.len(); }",
            "something other than its textures",
        ),
        (
            "fn t() { let output = ctx.run_ui(input, |_| {}); assert!(output.shapes.is_empty()); }",
            "bound to `output`",
        ),
        (
            "fn t() { let mut output: egui::FullOutput = ui.ctx().run_ui(input, |_| {}); output = other(); }",
            "bound to `output`",
        ),
    ] {
        let found = refused(source);
        assert_eq!(found.len(), 1, "{source}: {found:?}");
        assert!(found[0].contains(why), "{source}: {found:?}");
    }
}

#[test]
fn the_scan_accepts_an_output_cleared_or_handed_on() {
    for source in [
        "fn t() { let _ = crate::ui::login::test_output(ctx.run_ui(input, |_| {})); }",
        "fn t() { ctx.run_ui(input, |_| {}).textures_delta.clear(); }",
        "fn t() {\n    ctx.run_ui(input, |ui| {\n        show(ui);\n    })\n    .textures_delta\n    .clear();\n}",
        "fn t() { let mut output = ctx.run_ui(input, |_| {}); output.textures_delta.clear(); }",
        "fn t() { let output = ctx.run_ui(input, |_| {}); let shapes = text_shapes(output); }",
        "fn t() { let out = ctx.run_ui(input, |_| {}); slot.borrow_mut().1 = Some(out); }",
        "fn frame(ctx: &egui::Context) -> egui::FullOutput { ctx.run_ui(input, |_| {}) }",
        "fn t() { let frame = |events| ctx.run_ui(events, |_| {}); }",
        "fn t() { *slot.borrow_mut() = Some(ctx.run_ui(input, |_| {})); }",
        "fn t() { for _ in 0..2 { output = ctx.run_ui(input, |_| {}); } }",
        "fn t() { let (output, at) = (ctx.run_ui(input, |_| {}), 3); }",
        // neither a comment nor a literal is code
        "fn t() {\n    // let _ = ctx.run_ui(input, |_| {});\n    let text = \"ctx.run_ui(input);\";\n    /* ctx.run_ui(a); */\n}",
    ] {
        assert!(refused(source).is_empty(), "{source}: {:?}", refused(source));
    }
}

#[test]
fn a_marker_allows_a_call_and_fails_once_it_is_not_needed() {
    let marked = format!("fn t() {{\n    {MARKER} the delta is asserted on below\n    let _ = ctx.run_ui(input, |_| {{}});\n}}");
    let report = scan(&marked);
    assert!(report.refused.is_empty() && report.stale.is_empty());
    let at_the_end = format!("fn t() {{\n    ctx.run_ui(input, |_| {{}}); {MARKER} warmed up above\n}}");
    assert!(scan(&at_the_end).refused.is_empty());
    let unneeded = format!("fn t() {{\n    {MARKER} no longer true\n    ctx.run_ui(input, |_| {{}}).textures_delta.clear();\n}}");
    let report = scan(&unneeded);
    assert_eq!((report.refused.len(), report.stale), (0, vec![3]));
}

#[test]
fn comments_and_literals_are_blanked_at_their_offsets() {
    let source = "let a = \"x)\\\"\"; let b = r#\"y\"}\"#; let c = ')'; let d: &'static str = b\"z(\"; /* (/* [ */) */ e(); // }";
    let blanked = String::from_utf8(code(source)).expect("text");
    assert_eq!(blanked.len(), source.len());
    assert_eq!(
        blanked.split_whitespace().collect::<Vec<_>>().join(" "),
        "let a = ; let b = ; let c = ; let d: &'static str = ; e();"
    );
    // a lifetime is no character literal, a raw identifier no raw string
    let source = "fn f<'a>(r#type: &'a str) -> char { 'é' }";
    let blanked = String::from_utf8_lossy(&code(source)).into_owned();
    assert!(blanked.starts_with("fn f<'a>(r#type: &'a str) -> char {"), "{blanked}");
    assert!(!blanked.contains('é'));
}
