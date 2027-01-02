// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fslslpreproc.cpp
//     Copyright (c) 2010, Modular Systems
//     3-clause BSD
//     with changes by Tankmaster Finesmith (port from the NaCl viewer) and
//     Kadah Coba (__UNIXTIME__ macro) after a patch by WolfGang Senizen
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Copyright (c) 2010
// Modular Systems All rights reserved.
//
// Redistribution and use in source and binary forms, with or
// without modification, are permitted provided that the following
// conditions are met:
//
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above
//    copyright notice, this list of conditions and the following
//    disclaimer in the documentation and/or other materials provided
//    with the distribution.
// 3. Neither the name Modular Systems nor the names of its contributors
//    may be used to endorse or promote products derived from this
//    software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY MODULAR SYSTEMS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
// THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL MODULAR SYSTEMS OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
// THE POSSIBILITY OF SUCH DAMAGE.

//! FSLSLPreprocessor::start_process / encode / decode (Firestorm,
//! indra/newview/fslslpreproc.cpp, originally BSD-3-Clause; see the bundled
//! PREPROCESSOR-LICENSE.txt). The worker never blocks the viewer's frame.

use super::settings::ScriptSettings;
use aurora_net::scripts::MAX_SOURCE;
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

mod clock;
mod expression;
mod lex;
mod lsl;
mod macros;
mod passes;

const START: &str = "//start_unprocessed_text\n/*";
const END: &str = "*/\n//end_unprocessed_text";

pub(super) fn decode(source: &str) -> String {
    let Some(body) = source.strip_prefix(START).and_then(|s| s.split_once(END).map(|p| p.0)) else {
        return source.into();
    };
    let mut output = String::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        output.push(c);
        if matches!(c, '/' | '*') && chars.peek() == Some(&'|') {
            chars.next();
        }
    }
    output
}

fn encode(source: &str) -> String {
    let mut output = START.to_owned();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        output.push(c);
        if matches!(c, '/' | '*') && chars.peek().is_some_and(|c| matches!(c, '/' | '*' | '|')) {
            output.push('|');
        }
    }
    output.push_str(END);
    output.push_str("\n//nfo_preprocessor_version 0\n");
    output
}

#[derive(Clone, Default)]
pub(super) struct Environment {
    pub agent: Uuid,
    pub agent_name: String,
}
pub(super) struct Include {
    pub source: String,
    pub asset: Uuid,
}
pub(super) struct Request {
    pub id: Uuid,
    pub name: String,
    pub reply: mpsc::Sender<Result<Include, String>>,
}
/// Where a line of the uploaded text came from: `file` is None for the
/// script itself, else the include's name; `line` counts from 1.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Origin {
    pub file: Option<String>,
    pub line: usize,
}

pub(super) struct Output {
    pub uploaded: String,
    /// The origin of each line of `uploaded`, None for the unprocessed copy
    /// at its top and for lines the passes made up.
    pub origins: Vec<Option<Origin>>,
    #[cfg(test)]
    pub generated: String,
    pub mono: Option<bool>,
    pub warnings: Vec<String>,
}

pub(super) struct Job {
    pub done: mpsc::Receiver<Result<Output, String>>,
    pub includes: mpsc::Receiver<Request>,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub(super) fn start(source: String, name: String, settings: ScriptSettings, environment: Environment) -> Job {
    let (done_tx, done) = mpsc::channel();
    let (include_tx, includes) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    std::thread::spawn(move || {
        let mut loader = |include: &str, from: &str| -> Result<Include, String> {
            let (tx, rx) = mpsc::channel();
            include_tx
                .send(Request {
                    id: Uuid::new_v4(),
                    name: include.into(),
                    reply: tx,
                })
                .map_err(|_| aurora_i18n::tr!("script-preproc-cancelled").to_owned())?;
            let start = Instant::now();
            let result = loop {
                if stop.load(Ordering::Relaxed) {
                    return Err(aurora_i18n::tr!("script-preproc-cancelled").into());
                }
                if start.elapsed() > Duration::from_secs(45) {
                    return Err(aurora_i18n::tr!("script-preproc-include-timeout").into());
                }
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(result) => break result,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => return Err(aurora_i18n::tr!("script-preproc-cancelled").into()),
                }
            };
            match result {
                Ok(include) => Ok(include),
                Err(reason) if settings.disk_includes && !settings.include_directory.is_empty() => {
                    let root = std::path::Path::new(&settings.include_directory);
                    let from = std::path::Path::new(from);
                    let relative = from
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(|p| root.join(p).join(include));
                    let path = relative.filter(|p| p.is_file()).unwrap_or_else(|| root.join(include));
                    if !path.is_file() {
                        // no file on disk either: why the inventory's was not used
                        return Err(reason);
                    }
                    super::files::read(&path, false).map(|source| Include {
                        source,
                        asset: Uuid::nil(),
                    })
                }
                Err(reason) => Err(reason),
            }
        };
        let result = process_inner(
            &source,
            &name,
            &settings,
            &environment,
            &mut loader,
            Some(Instant::now() + Duration::from_secs(60)),
            &stop,
        );
        let _ = done_tx.send(result);
    });
    Job { done, includes, cancelled }
}

struct Conditional {
    parent: bool,
    active: bool,
    taken: bool,
    otherwise: bool,
}

struct Processor<'a, F> {
    definitions: macros::Definitions,
    once: HashSet<String>,
    loader: &'a mut F,
    warnings: Vec<String>,
    operations: usize,
    /// The files read, by the index their line markers carry.
    files: Vec<String>,
}

#[cfg(test)]
pub(super) fn process<F>(
    source: &str,
    name: &str,
    settings: &ScriptSettings,
    environment: &Environment,
    loader: &mut F,
) -> Result<Output, String>
where
    F: FnMut(&str, &str) -> Result<Include, String>,
{
    process_inner(source, name, settings, environment, loader, None, &AtomicBool::new(false))
}

fn process_inner<F>(
    source: &str,
    name: &str,
    settings: &ScriptSettings,
    environment: &Environment,
    loader: &mut F,
    deadline: Option<Instant>,
    cancelled: &AtomicBool,
) -> Result<Output, String>
where
    F: FnMut(&str, &str) -> Result<Include, String>,
{
    let mut definitions = macros::Definitions::new();
    let (date, time) = clock::builtins();
    for (name, value) in [
        ("__AGENTID__", lex::quoted(&environment.agent.to_string())),
        ("__AGENTKEY__", lex::quoted(&environment.agent.to_string())),
        ("__AGENTIDRAW__", environment.agent.to_string()),
        ("__AGENTNAME__", lex::quoted(&environment.agent_name)),
        ("__DATE__", lex::quoted(&date)),
        ("__TIME__", lex::quoted(&time)),
        ("__STDC__", "1".into()),
        // Wave's default C++ mode with variadics, as configured by Firestorm.
        // https://www.boost.org/doc/libs/latest/libs/wave/doc/predefined_macros.html
        ("__cplusplus", "199711L".into()),
        ("__BASE_FILE__", lex::quoted(name)),
        (
            "__UNIXTIME__",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .to_string(),
        ),
    ] {
        definitions.insert(name.into(), macros::object(&value));
    }
    for name in ["list", "float", "integer", "key", "rotation", "quaternion", "string", "vector"] {
        let (key, def) = macros::define(&format!("{name}(...) (({name})(__VA_ARGS__))"))?;
        definitions.insert(key, def);
    }
    let mut processor = Processor {
        definitions,
        once: HashSet::new(),
        loader,
        warnings: Vec::new(),
        operations: 0,
        files: Vec::new(),
    };
    let mut generated = processor.file(source, name, Uuid::nil(), 0)?;
    if settings.lazy_lists || processor.definitions.contains_key("USE_LAZY_LISTS") {
        generated = lsl::lazy_lists(&generated)?;
    }
    if settings.switches || processor.definitions.contains_key("USE_SWITCHES") {
        generated = lsl::switches(&generated)?;
    }
    // Optimization passes, in this order, on the lowered standard LSL:
    // inlining first (its copied body can then use the constant and
    // cast passes), constant globals next (a substituted reference can
    // make another global's initializer a literal, and a cast around
    // it removable), pure builtin folding, constant-expression
    // folding with dead-branch and unreachable-code removal (now the
    // substituted and inlined text is literal), local constant
    // propagation and dead locals, default initializers, redundant
    // casts, integer increment rewriting, the long-standing
    // unused-code removal, and name shortening last so it only sees
    // code that survives. Each pass is independent: with every switch
    // off the generated text is the plain preprocessed output, and
    // with only `optimize` on it is exactly the output this pipeline
    // produced before the other passes existed. The passes rewrite
    // spans of the generated text only, so the line markers (and with
    // them the origins) of untouched text survive, and the original
    // source wrapped below is never rewritten.
    // The job was cancelled (its editor closed): stop here rather
    // than spending the worker's time on passes nobody will read.
    // The loop passes also watch the deadline between iterations and
    // return their current, still valid text when it passes.
    if cancelled.load(Ordering::Relaxed) {
        return Err(aurora_i18n::tr!("script-preproc-cancelled").into());
    }
    if settings.optimize_inline {
        generated = passes::inline_helpers_by(&generated, deadline);
    }
    if settings.optimize_const_globals {
        generated = passes::const_globals_by(&generated, deadline);
    }
    if settings.optimize_builtin_folds {
        generated = passes::fold_builtin_calls_by(&generated, deadline);
    }
    if settings.optimize_folding {
        generated = passes::fold_constants_by(&generated, deadline);
    }
    if settings.optimize_local_constants {
        generated = passes::local_constants_by(&generated, deadline);
    }
    if settings.optimize_defaults {
        generated = passes::remove_defaults(&generated);
    }
    if settings.optimize_casts {
        generated = passes::remove_casts(&generated);
    }
    if settings.optimize_increments {
        generated = passes::rewrite_increments(&generated);
    }
    if settings.optimize {
        generated = lsl::optimize(&generated);
    }
    if settings.optimize_short_names {
        generated = passes::short_names(&generated);
    }
    let (generated, generated_origins) = strip_markers(&generated, &processor.files);
    // FSLSLPreprocessor puts the unprocessed copy first, so the compiler's
    // lines count it too: its lines have no origin
    let head = format!("{}\n", encode(source));
    let mut origins = vec![None; head.matches('\n').count()];
    origins.extend(generated_origins);
    let uploaded = format!("{head}{generated}");
    if uploaded.len() > MAX_SOURCE {
        return Err(aurora_i18n::tr!("script-source-too-large").into());
    }
    let mono = if source.lines().any(|line| line == "//mono") {
        Some(true)
    } else if source.lines().any(|line| line == "//lsl2") {
        Some(false)
    } else {
        None
    };
    Ok(Output {
        uploaded,
        origins,
        #[cfg(test)]
        generated,
        mono,
        warnings: processor.warnings,
    })
}

impl<F> Processor<'_, F>
where
    F: FnMut(&str, &str) -> Result<Include, String>,
{
    fn file(&mut self, source: &str, name: &str, asset: Uuid, depth: usize) -> Result<String, String> {
        if self.once.contains(name) {
            return Ok(String::new());
        }
        if depth > 32 || source.len() > MAX_SOURCE {
            return Err(aurora_i18n::tr!("script-preproc-include-limit").into());
        }
        let saved: Vec<_> = [
            "__FILE__",
            "__SHORTFILE__",
            "__ASSETID__",
            "__ASSETIDRAW__",
            "__LINE__",
            "__INCLUDE_LEVEL__",
        ]
        .map(|name| (name, self.definitions.get(name).cloned()))
        .into();
        self.definitions.insert("__FILE__".into(), macros::object(&lex::quoted(name)));
        self.definitions
            .insert("__INCLUDE_LEVEL__".into(), macros::object(&depth.to_string()));
        self.definitions.insert(
            "__SHORTFILE__".into(),
            macros::object(&lex::quoted(
                std::path::Path::new(name).file_name().and_then(|n| n.to_str()).unwrap_or(name),
            )),
        );
        self.definitions
            .insert("__ASSETID__".into(), macros::object(&lex::quoted(&asset.to_string())));
        self.definitions
            .insert("__ASSETIDRAW__".into(), macros::object(&asset.to_string().replace('-', "_")));
        let index = self.files.len();
        self.files.push(name.to_owned());
        let tokens = lex::lex(&decode(source));
        for token in &tokens {
            let incomplete = match token.kind {
                lex::Kind::Comment => token.text.starts_with("/*") && !token.text.ends_with("*/"),
                lex::Kind::String => {
                    token.text.len() < 2
                        || token.text.as_bytes().first() != token.text.as_bytes().last()
                        || token.text[..token.text.len() - 1].chars().rev().take_while(|c| *c == '\\').count() % 2 != 0
                }
                _ => false,
            };
            if incomplete {
                return Err(diagnostic(name, token.line - 1, aurora_i18n::tr!("script-preproc-directive")));
            }
        }
        let clean: String = tokens
            .into_iter()
            .map(|t| {
                if t.kind == lex::Kind::Comment {
                    t.text.chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect()
                } else {
                    t.text
                }
            })
            .collect();
        let mut lines = clean.lines().enumerate().peekable();
        let mut output = String::new();
        let mut stack: Vec<Conditional> = Vec::new();
        let mut pending = Vec::new();
        let mut logical_offset: i64 = 0;
        while let Some((line, text)) = lines.next() {
            self.operations += 1;
            if self.operations > 100_000 {
                return Err(aurora_i18n::tr!("script-preproc-expansion-limit").into());
            }
            let mut text = text.to_owned();
            while text.ends_with('\\') {
                text.pop();
                if let Some((_, next)) = lines.next() {
                    text.push_str(next);
                } else {
                    return Err(diagnostic(name, line, aurora_i18n::tr!("script-preproc-directive")));
                }
            }
            let logical_line = (line as i64 + 1 + logical_offset).max(1) as usize;
            self.definitions
                .insert("__LINE__".into(), macros::object(&logical_line.to_string()));
            let active = stack.last().is_none_or(|s| s.active);
            let result = (|| -> Result<(), String> {
                if let Some(directive) = text.trim_start().strip_prefix('#') {
                    self.flush(&mut pending, &mut output, index)?;
                    let directive = directive.trim_start();
                    let end = directive.find(char::is_whitespace).unwrap_or(directive.len());
                    let command = &directive[..end];
                    let argument = directive[end..].trim();
                    match command {
                        "if" | "ifdef" | "ifndef" => {
                            if command != "if" && !identifier(argument) {
                                return Err(aurora_i18n::tr!("script-preproc-directive").into());
                            }
                            let matched = active
                                && if command == "if" {
                                    macros::condition(argument, &self.definitions, logical_line)?
                                } else {
                                    self.definitions.contains_key(argument) == (command == "ifdef")
                                };
                            stack.push(Conditional {
                                parent: active,
                                active: matched,
                                taken: matched,
                                otherwise: false,
                            });
                        }
                        "elif" => {
                            let state = stack
                                .last_mut()
                                .ok_or_else(|| aurora_i18n::tr!("script-preproc-conditional").to_owned())?;
                            if state.otherwise {
                                return Err(aurora_i18n::tr!("script-preproc-conditional").into());
                            }
                            state.active = state.parent && !state.taken && macros::condition(argument, &self.definitions, logical_line)?;
                            state.taken |= state.active;
                        }
                        "else" => {
                            if !argument.is_empty() {
                                return Err(aurora_i18n::tr!("script-preproc-directive").into());
                            }
                            let state = stack
                                .last_mut()
                                .ok_or_else(|| aurora_i18n::tr!("script-preproc-conditional").to_owned())?;
                            if state.otherwise {
                                return Err(aurora_i18n::tr!("script-preproc-conditional").into());
                            }
                            state.active = state.parent && !state.taken;
                            state.taken = true;
                            state.otherwise = true;
                        }
                        "endif" => {
                            if !argument.is_empty() {
                                return Err(aurora_i18n::tr!("script-preproc-directive").into());
                            }
                            stack
                                .pop()
                                .ok_or_else(|| aurora_i18n::tr!("script-preproc-conditional").to_owned())?;
                        }
                        _ if !active => {}
                        "define" => {
                            let (name, definition) = macros::define(argument)?;
                            self.definitions.insert(name, definition);
                        }
                        "undef" => {
                            if !identifier(argument) {
                                return Err(aurora_i18n::tr!("script-preproc-directive").into());
                            }
                            self.definitions.remove(argument);
                        }
                        "include" => {
                            // A "file" or <file> header name is taken as written, like Boost.Wave
                            // (C99 6.10.2): only the macro form `#include NAME` is expanded, so a
                            // header that defines a path component as a macro (e.g. an empty
                            // `#define LIB`) does not break later `<LIB/...>` includes.
                            let expanded = if argument.starts_with('"') || argument.starts_with('<') {
                                argument.to_owned()
                            } else {
                                let mut tokens = lex::lex(argument);
                                for token in &mut tokens {
                                    token.line = logical_line;
                                }
                                lex::join(&macros::expand(&tokens, &self.definitions)?)
                            };
                            let expanded = expanded.trim();
                            let include = expanded
                                .strip_prefix('"')
                                .and_then(|s| s.strip_suffix('"'))
                                .or_else(|| expanded.strip_prefix('<').and_then(|s| s.strip_suffix('>')))
                                .filter(|s| !s.is_empty())
                                .ok_or_else(|| aurora_i18n::tr!("script-preproc-directive").to_owned())?;
                            if !self.once.contains(include) {
                                let loaded = (self.loader)(include, name)?;
                                output.push_str(&self.file(&loaded.source, include, loaded.asset, depth + 1)?);
                            }
                        }
                        "pragma" if argument == "once" => {
                            self.once.insert(name.into());
                        }
                        "pragma" => {}
                        "line" => {
                            let tokens = lex::code(&lex::join(&macros::expand(&lex::lex(argument), &self.definitions)?));
                            let next: usize = tokens
                                .first()
                                .and_then(|t| t.text.parse().ok())
                                .filter(|n| *n > 0 && *n <= i32::MAX as usize)
                                .ok_or_else(|| aurora_i18n::tr!("script-preproc-directive").to_owned())?;
                            logical_offset = next as i64 - line as i64 - 2;
                            if let Some(filename) = tokens.get(1) {
                                if filename.kind != lex::Kind::String || tokens.len() != 2 {
                                    return Err(aurora_i18n::tr!("script-preproc-directive").into());
                                }
                                self.definitions.insert("__FILE__".into(), macros::object(&filename.text));
                            }
                        }
                        "error" => return Err(argument.into()),
                        "warning" => self.warnings.push(diagnostic(name, line, argument)),
                        "" => {}
                        _ => return Err(aurora_i18n::tr!("script-preproc-directive").into()),
                    }
                } else if active {
                    let mut tokens = lex::lex(&format!("{text}\n"));
                    for token in &mut tokens {
                        token.line = logical_line;
                    }
                    pending.extend(tokens);
                }
                if output.len() > MAX_SOURCE {
                    return Err(aurora_i18n::tr!("script-preproc-expansion-limit").into());
                }
                Ok(())
            })();
            result.map_err(|e| diagnostic(name, line, &e))?;
        }
        self.flush(&mut pending, &mut output, index)
            .map_err(|e| diagnostic(name, clean.lines().count(), &e))?;
        if !stack.is_empty() {
            return Err(diagnostic(
                name,
                clean.lines().count(),
                aurora_i18n::tr!("script-preproc-conditional"),
            ));
        }
        for (key, value) in saved {
            if let Some(value) = value {
                self.definitions.insert(key.into(), value);
            } else {
                self.definitions.remove(key);
            }
        }
        Ok(output)
    }

    /// The pending lines, expanded, each line ended by a marker of where it
    /// came from (`strip_markers`).
    fn flush(&self, pending: &mut Vec<lex::Token>, output: &mut String, file: usize) -> Result<(), String> {
        if !pending.is_empty() {
            let mut tokens = macros::expand(pending, &self.definitions)?;
            for token in &mut tokens {
                if token.kind == lex::Kind::Space && token.text.contains('\n') {
                    let mut line = token.line;
                    let mut text = String::with_capacity(token.text.len() + 16);
                    for c in token.text.chars() {
                        if c == '\n' {
                            text.push_str(&format!("{MARK}{file}:{line}*/"));
                            line += 1;
                        }
                        text.push(c);
                    }
                    token.text = text;
                }
            }
            output.push_str(&lex::join(&tokens));
            pending.clear();
            if output.len() > MAX_SOURCE {
                return Err(aurora_i18n::tr!("script-preproc-expansion-limit").into());
            }
        }
        Ok(())
    }
}

/// Opens a line marker: a comment the later passes keep or drop like any
/// other, which no script writes (a control character). The space keeps a
/// line ending in `/` from reading `//`; it goes with the marker.
const MARK: &str = " /*\u{1}";

/// The text without its line markers, and each line's origin: its first
/// marker's, else the line after the previous origin's (the passes may drop
/// a marker with the text around it, as the optimizer does after a `}`).
fn strip_markers(text: &str, files: &[String]) -> (String, Vec<Option<Origin>>) {
    let mut output = String::with_capacity(text.len());
    let mut origins = Vec::new();
    let mut previous: Option<Origin> = None;
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        let mut found = None;
        while let Some(at) = rest.find(MARK) {
            output.push_str(&rest[..at]);
            let marker = &rest[at + MARK.len()..];
            let Some(end) = marker.find("*/") else {
                rest = &rest[at..];
                break;
            };
            if found.is_none()
                && let Some((file, number)) = marker[..end].split_once(':')
                && let (Ok(file), Ok(number)) = (file.parse::<usize>(), number.parse::<usize>())
            {
                found = Some(Origin {
                    file: if file == 0 { None } else { files.get(file).cloned() },
                    line: number,
                });
            }
            rest = &marker[end + 2..];
        }
        output.push_str(rest);
        let origin = found.or_else(|| previous.clone().map(|o| Origin { line: o.line + 1, ..o }));
        origins.push(origin.clone());
        previous = origin;
    }
    (output, origins)
}

/// A compile error of the uploaded text told where it is in the script: an
/// error of the script itself moves to its own line (true: the click opens
/// the source), one of an include names the file and its line. The server
/// counts its lines from 1. Without an origin the error stays as it came.
pub(super) fn map_error(error: &str, origins: &[Option<Origin>]) -> (String, bool) {
    let Some((line, column)) = super::editing::error_location(error) else {
        return (error.into(), false);
    };
    match origins.get(line.saturating_sub(1)).cloned().flatten() {
        Some(Origin { file: None, line }) => {
            let rest = error.split_once(')').map_or("", |(_, rest)| rest);
            (format!("({line}, {column}){rest}"), true)
        }
        Some(Origin { file: Some(file), line }) => (
            format!(
                "{error} {}",
                aurora_i18n::tr!("script-error-in-include", file = file.as_str(), line = line.to_string())
            ),
            false,
        ),
        None => (error.into(), false),
    }
}

fn diagnostic(file: &str, line: usize, message: &str) -> String {
    // Callers pass the editor's 0-based line; diagnostics carry the
    // compiler's 1-based one, like a server error.
    format!("({}, 0) {file}: {message}", line + 1)
}

fn identifier(text: &str) -> bool {
    let tokens = lex::code(text);
    tokens.len() == 1 && tokens[0].kind == lex::Kind::Word
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encoded_source_roundtrips_comments_delimiters_and_unicode() {
        for source in ["// hello\n/* */\n/|*|//\\ あé", "", "default { state_entry() {} }"] {
            assert_eq!(decode(&format!("{}\ndefault {{}}", encode(source))), source);
        }
        assert_eq!(decode("//start_unprocessed_text\n/*broken"), "//start_unprocessed_text\n/*broken");
    }
    #[test]
    fn includes_conditions_macros_and_original_source_are_preserved() {
        let settings = ScriptSettings {
            optimize: false,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let source = "#define CHANNEL 0\n#include \"library.lsl\"\n#include \"library.lsl\"\n#if defined(CHANNEL) && CHANNEL == 0\ndefault { state_entry() { greet(); } }\n#else\n#error wrong branch\n#endif";
        let mut calls = 0;
        let output = process(source, "main", &settings, &Environment::default(), &mut |name, _| {
            assert_eq!(name, "library.lsl");
            calls += 1;
            Ok(Include {
                source: "#pragma once\ngreet() { llSay(CHANNEL, __SHORTFILE__); }".into(),
                asset: Uuid::nil(),
            })
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert!(output.generated.contains("llSay(0, \"library.lsl\")"));
        assert!(!output.generated.contains("wrong branch"));
        assert_eq!(decode(&output.uploaded), source);
    }

    #[test]
    fn header_names_are_not_macro_expanded() {
        let settings = ScriptSettings {
            optimize: false,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        // `kit/core` defines its own folder name as an empty macro, then the
        // later <kit/...> and "kit/..." includes must still name the files.
        let source =
            "#include <kit/core>\n#include <kit/extra>\n#include \"kit/quoted\"\n#define HEADER \"kit/macro\"\n#include HEADER\ndefault {}";
        let mut requested = Vec::new();
        let output = process(source, "main", &settings, &Environment::default(), &mut |name, _| {
            requested.push(name.to_owned());
            let source = match name {
                "kit/core" => "#define kit\n#define extra\nint core;",
                _ => "int other;",
            };
            Ok(Include {
                source: source.into(),
                asset: Uuid::nil(),
            })
        })
        .unwrap();
        assert_eq!(requested, ["kit/core", "kit/extra", "kit/quoted", "kit/macro"]);
        assert!(output.generated.contains("int core;"));
    }

    #[test]
    fn malformed_conditions_and_recursive_includes_fail_without_uploading() {
        let settings = ScriptSettings::default();
        for source in ["#if 1\ndefault {}", "#else\n", "#define F(x) x\nF(1,2)", "#include \"loop\""] {
            let result = process(source, "main", &settings, &Environment::default(), &mut |_, _| {
                Ok(Include {
                    source: source.into(),
                    asset: Uuid::nil(),
                })
            });
            assert!(result.is_err(), "{source}");
        }
    }

    #[test]
    fn multiline_macros_line_directives_and_unterminated_input_are_handled() {
        let settings = ScriptSettings {
            optimize: false,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let output = process(
            "#define F(x) x\n#define ALIAS F\n#define WHERE __LINE__\nALIAS\n(42)\nWHERE\n#line 100 \"virtual.lsl\"\nWHERE __FILE__",
            "main",
            &settings,
            &Environment::default(),
            &mut |_, _| unreachable!(),
        )
        .unwrap();
        assert!(output.generated.contains("42\n6\n100 \"virtual.lsl\""), "{}", output.generated);
        let output = process(
            "\n#if __LINE__ == 2\ncorrect\n#else\n#error incorrect line\n#endif",
            "main",
            &settings,
            &Environment::default(),
            &mut |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(output.generated, "\ncorrect\n");
        for source in ["/* missing end", "\"missing end", "\"escaped end\\\""] {
            assert!(process(source, "main", &settings, &Environment::default(), &mut |_, _| unreachable!()).is_err());
        }
    }

    #[test]
    fn compile_error_lines_map_back_to_the_script_and_its_includes() {
        // #5064: the server counts the unprocessed copy at the top and the
        // generated lines, the editor shows the script's own lines
        let settings = ScriptSettings {
            optimize: false,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let source = "#include \"lib.lsl\"\n// ends in a slash /\ndefault {\n    state_entry() { bad; }\n}";
        let output = process(source, "main", &settings, &Environment::default(), &mut |_, _| {
            Ok(Include {
                source: "helper() {\n    oops;\n}".into(),
                asset: Uuid::nil(),
            })
        })
        .unwrap();
        assert!(!output.uploaded.contains('\u{1}'), "no marker is uploaded");
        assert_eq!(output.origins.len(), output.uploaded.lines().count());
        let lines: Vec<&str> = output.uploaded.split('\n').collect();
        let at = |text: &str| lines.iter().rposition(|l| l.contains(text)).expect(text);
        // main script: the error goes to its line in the editor, in
        // the compiler's 1-based counting like the error that came in
        let (error, in_source) = map_error(
            &format!("({}, 20) : ERROR : Name not defined within scope", at("bad;") + 1),
            &output.origins,
        );
        assert!(in_source);
        assert_eq!(error, "(4, 20) : ERROR : Name not defined within scope");
        // include: the error names the file and its own line (1-based)
        let (error, in_source) = map_error(&format!("({}, 4) : ERROR : Syntax error", at("oops;") + 1), &output.origins);
        assert!(!in_source);
        assert!(error.starts_with(&format!("({}, 4) : ERROR : Syntax error ", at("oops;") + 1)));
        assert!(error.contains("lib.lsl") && error.contains('2'), "{error}");
        // the unprocessed copy and unknown lines stay as they came
        assert_eq!(
            map_error("(0, 0) : ERROR : x", &output.origins),
            ("(0, 0) : ERROR : x".into(), false)
        );
        assert_eq!(map_error("no location", &output.origins), ("no location".into(), false));
    }

    #[test]
    fn a_line_whose_marker_was_dropped_follows_the_previous_one() {
        let files = vec!["main".to_owned(), "lib.lsl".to_owned()];
        let text = format!("a{MARK}0:4*/\nb\nc{MARK}1:9*/{MARK}0:1*/\nd");
        let (stripped, origins) = strip_markers(&text, &files);
        assert_eq!(stripped, "a\nb\nc\nd");
        let origin = |file: Option<&str>, line| {
            Some(Origin {
                file: file.map(str::to_owned),
                line,
            })
        };
        assert_eq!(
            origins,
            vec![
                origin(None, 4),
                origin(None, 5),
                origin(Some("lib.lsl"), 9),
                origin(Some("lib.lsl"), 10)
            ]
        );
    }

    #[test]
    fn optimization_switches_generate_code_and_keep_the_original_and_origins() {
        let source = "integer UNUSED_VALUE_HERE = 5;\ninteger CHANNEL_VALUE_HERE = 42;\ninteger tally_counter = 0;\ndefault {\n    state_entry() {\n        integer local_channel = 7;\n        tally_counter = tally_counter + 1;\n        llSay(local_channel, (string)(40 + 2));\n        llSay(0, (string)llStringLength(\"abcd\"));\n        bad_token_here;\n    }\n}";
        let base = ScriptSettings {
            optimize: false,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let plain = process(source, "main", &base, &Environment::default(), &mut |_, _| unreachable!()).unwrap();
        assert!(plain.generated.contains("CHANNEL_VALUE_HERE"), "plain:\n{}", plain.generated);
        assert!(plain.generated.contains("40 + 2"), "plain:\n{}", plain.generated);
        // only the long-standing unused-code switch: prior behavior
        let only_unused = ScriptSettings {
            optimize: true,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let prior = process(source, "main", &only_unused, &Environment::default(), &mut |_, _| unreachable!()).unwrap();
        assert!(!prior.generated.contains("UNUSED_VALUE_HERE"), "prior:\n{}", prior.generated);
        assert!(
            !prior.generated.contains("CHANNEL_VALUE_HERE"),
            "prior: the unused pass already drops it:\n{}",
            prior.generated
        );
        assert!(prior.generated.contains("40 + 2"), "prior:\n{}", prior.generated);
        assert!(
            prior.generated.contains("tally_counter = tally_counter + 1"),
            "prior:\n{}",
            prior.generated
        );
        // every optimization switch on
        let all = ScriptSettings {
            optimize: true,
            optimize_defaults: true,
            optimize_casts: true,
            optimize_const_globals: true,
            optimize_short_names: true,
            optimize_inline: true,
            optimize_folding: true,
            optimize_local_constants: true,
            optimize_increments: true,
            optimize_builtin_folds: true,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let output = process(source, "main", &all, &Environment::default(), &mut |_, _| unreachable!()).unwrap();
        assert!(!output.generated.contains("UNUSED_VALUE_HERE"), "all:\n{}", output.generated);
        assert!(!output.generated.contains("CHANNEL_VALUE_HERE"), "all:\n{}", output.generated);
        assert!(!output.generated.contains("local_channel"), "all:\n{}", output.generated);
        assert!(!output.generated.contains("40 + 2"), "all:\n{}", output.generated);
        assert!(!output.generated.contains("llStringLength"), "all:\n{}", output.generated);
        assert!(output.generated.contains("++"), "all:\n{}", output.generated);
        assert!(!output.uploaded.contains('\u{1}'), "no marker is uploaded");
        assert_eq!(decode(&output.uploaded), source, "the original source round-trips");
        assert_eq!(output.origins.len(), output.uploaded.lines().count());
        // a compiler error on the rewritten bad line still leads to
        // its line in the editable source (line 10, 1-based)
        let lines: Vec<&str> = output.uploaded.split('\n').collect();
        let at = lines.iter().rposition(|l| l.contains("bad_token_here")).expect("bad line");
        let (error, in_source) = map_error(&format!("({at}, 4) : ERROR : Syntax error"), &output.origins);
        assert!(in_source, "{error}");
        assert!(error.starts_with("(9, 4)"), "{error}:\n{}", output.generated);
    }

    /// Times the whole pipeline on a generated many-helper script.
    /// Ignored: a measurement, not a correctness check. Run with
    /// `cargo test --workspace many_helpers_processing_time -- --ignored --nocapture`.
    #[test]
    #[ignore = "performance measurement"]
    fn many_helpers_processing_time() {
        let mut source = String::new();
        for i in 0..240 {
            source.push_str(&format!("integer global_value_{i} = {i};\n"));
        }
        for i in 0..240 {
            source.push_str(&format!(
                "announce_helper_{i}(integer channel_value_{i}) {{ llSay(channel_value_{i}, \"x\"); }}\n"
            ));
        }
        source.push_str("default { state_entry() {\n");
        for i in 0..240 {
            source.push_str(&format!(
                "integer local_value_{i} = global_value_{i};\nannounce_helper_{i}((integer)local_value_{i});\n"
            ));
        }
        source.push_str("} }");
        let settings = ScriptSettings {
            optimize: true,
            optimize_defaults: true,
            optimize_casts: true,
            optimize_const_globals: true,
            optimize_short_names: true,
            optimize_inline: true,
            optimize_folding: true,
            optimize_local_constants: true,
            optimize_increments: true,
            optimize_builtin_folds: true,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let start = Instant::now();
        let output = process(&source, "main", &settings, &Environment::default(), &mut |_, _| unreachable!()).unwrap();
        eprintln!(
            "many-helpers process: {:?} (source {} chars, generated {} chars)",
            start.elapsed(),
            source.len(),
            output.generated.len()
        );
    }

    #[test]
    fn each_optimization_switch_works_on_its_own_through_the_pipeline() {
        let source = "integer CHANNEL_VALUE_HERE = 42;\ninteger tally_counter = 0;\nannounce_greeting(integer channel_to_use) { llSay(channel_to_use, \"Hello\"); }\ndefault {\n    state_entry() {\n        integer local_channel = 7;\n        announce_greeting((integer)CHANNEL_VALUE_HERE);\n        tally_counter = tally_counter + 1;\n        llSay(local_channel, (string)(40 + 2));\n        llSay(0, (string)llStringLength(\"abcd\"));\n    }\n}";
        let base = ScriptSettings {
            optimize: false,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let cases: [(&str, fn(&mut ScriptSettings)); 9] = [
            ("defaults", |s| s.optimize_defaults = true),
            ("casts", |s| s.optimize_casts = true),
            ("const globals", |s| s.optimize_const_globals = true),
            ("short names", |s| s.optimize_short_names = true),
            ("inline", |s| s.optimize_inline = true),
            ("folding", |s| s.optimize_folding = true),
            ("local constants", |s| s.optimize_local_constants = true),
            ("increments", |s| s.optimize_increments = true),
            ("builtin folds", |s| s.optimize_builtin_folds = true),
        ];
        for (name, turn_on) in cases {
            let mut settings = base.clone();
            turn_on(&mut settings);
            let output = process(source, "main", &settings, &Environment::default(), &mut |_, _| unreachable!())
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(decode(&output.uploaded), source, "{name}");
            assert!(!output.uploaded.contains('\u{1}'), "{name}: no marker is uploaded");
            let generated = &output.generated;
            match name {
                "defaults" => {
                    assert!(generated.contains("integer tally_counter;"), "{name}:\n{generated}");
                    assert!(generated.contains("CHANNEL_VALUE_HERE"), "{name}:\n{generated}");
                    assert!(generated.contains("40 + 2"), "{name}:\n{generated}");
                }
                "casts" => {
                    assert!(generated.contains("announce_greeting(CHANNEL_VALUE_HERE)"), "{name}:\n{generated}");
                    assert!(generated.contains("tally_counter = tally_counter + 1"), "{name}:\n{generated}");
                }
                "const globals" => {
                    assert!(!generated.contains("CHANNEL_VALUE_HERE"), "{name}:\n{generated}");
                    assert!(generated.contains("announce_greeting((integer)42)"), "{name}:\n{generated}");
                }
                "short names" => {
                    assert!(!generated.contains("CHANNEL_VALUE_HERE"), "{name}:\n{generated}");
                    assert!(!generated.contains("tally_counter"), "{name}:\n{generated}");
                    assert!(generated.contains("llStringLength"), "{name}:\n{generated}");
                    assert!(generated.contains("40 + 2"), "{name}:\n{generated}");
                }
                "inline" => {
                    assert!(!generated.contains("announce_greeting"), "{name}:\n{generated}");
                    assert!(generated.contains("CHANNEL_VALUE_HERE"), "{name}:\n{generated}");
                }
                "folding" => {
                    assert!(!generated.contains("40 + 2"), "{name}:\n{generated}");
                    assert!(generated.contains("\"42\""), "{name}:\n{generated}");
                    assert!(generated.contains("CHANNEL_VALUE_HERE"), "{name}:\n{generated}");
                }
                "local constants" => {
                    assert!(!generated.contains("local_channel"), "{name}:\n{generated}");
                    assert!(generated.contains("llSay(7,"), "{name}:\n{generated}");
                    assert!(generated.contains("CHANNEL_VALUE_HERE"), "{name}:\n{generated}");
                }
                "increments" => {
                    assert!(generated.contains("++tally_counter;"), "{name}:\n{generated}");
                    assert!(generated.contains("40 + 2"), "{name}:\n{generated}");
                }
                "builtin folds" => {
                    assert!(!generated.contains("llStringLength"), "{name}:\n{generated}");
                    assert!(generated.contains("(string)4"), "{name}:\n{generated}");
                    assert!(generated.contains("40 + 2"), "{name}:\n{generated}");
                }
                other => panic!("unknown pipeline case {other}"),
            }
        }
    }
}
