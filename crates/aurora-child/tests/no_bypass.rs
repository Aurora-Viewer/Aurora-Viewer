//! No program is started around `aurora_child`: production code of every
//! crate builds its `Command` as it likes and hands it to `spawn`, `status`
//! or `output` of this crate, which on Linux start it without the graphics
//! card's file. Comments and test code (a `#[cfg(test)]` module, `tests.rs`,
//! `*_tests.rs`, `tests/`, `examples/`) are free.
//!
//! A line that is a reviewed exception carries `child-guard:` and the
//! reason, at its end or in the comment lines right above it. The dialogs of
//! the `rfd` crate and the web links of `egui-winit` start their own
//! programs: this test cannot see inside a dependency. It reads the text, not
//! the types: a command under a name that does not say so, or in a file that
//! never names the standard library's, passes it.

use std::path::{Path, PathBuf};

#[path = "../../test_paths.rs"]
mod test_paths;

/// The calls of the standard library that start a program, and what gives
/// one a file of the viewer's own.
const FORBIDDEN: &[&str] = &[
    ".spawn()",
    ".output()",
    ".status()",
    ".exec()",
    "Command::spawn",
    "Command::output",
    "Command::status",
    "Stdio::from(",
    ".pre_exec(",
    "libc::fork",
    "libc::vfork",
    "libc::posix_spawn",
    "libc::exec",
    "libc::system(",
];

/// Not parts of the viewer: the compiler wrapper; and this crate itself.
const OUTSIDE: &[&str] = &["aurora-build-gate", "aurora-child"];

fn rust_files(folder: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            out.push(path);
        }
    }
}

/// The start of the statement that line `n` ends: rustfmt gives a call chain
/// one link a line, further in than the line it starts on.
fn statement(lines: &[&str], n: usize) -> usize {
    let indent = |line: &str| line.len() - line.trim_start().len();
    if n == 0 || !lines[n].trim_start().starts_with('.') {
        return n;
    }
    let further_in = |line: &&&str| line.trim().is_empty() || indent(line) >= indent(lines[n]);
    n - lines[..n].iter().rev().take_while(further_in).count().min(n - 1) - 1
}

/// A stream set to something that is not a `Stdio`: a file of the viewer's.
fn stream_of_a_file(code: &str) -> bool {
    [".stdin(", ".stdout(", ".stderr("].iter().any(|call| {
        code.split(call).skip(1).any(|rest| {
            // what this one is given, without the streams set after it
            let given = rest.split(".std").next().unwrap_or_default();
            !given.is_empty() && !given.starts_with("if ") && !given.contains("Stdio::")
        })
    })
}

/// Which lines are test code: inside a `#[cfg(test)]` module, to the brace
/// that closes it, as rustfmt places it.
fn in_tests(lines: &[&str]) -> Vec<bool> {
    let mut tests = vec![false; lines.len()];
    let mut n = 0;
    while n < lines.len() {
        let module = lines.get(n + 1).copied().unwrap_or_default();
        let inner = module.trim_start();
        if lines[n].trim_start() == "#[cfg(test)]" && inner.starts_with("mod ") && module.ends_with('{') {
            let close = format!("{}}}", &module[..module.len() - inner.len()]);
            let end = (n + 2..lines.len()).find(|&at| lines[at] == close).unwrap_or(lines.len());
            tests[n..end].fill(true);
            n = end;
        }
        n += 1;
    }
    tests
}

/// The calls of `source` that start a program around the rule: line number
/// and pattern.
fn found(source: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let tests = in_tests(&lines);
    // other types have a `spawn` or an `output` too (the particles, the
    // photo's sizes): only in files that know the standard library's Command
    // outside their tests
    let names = |word: &str| lines.iter().zip(&tests).any(|(line, test)| !test && line.contains(word));
    if !names("process::Command") && !(names("process::{") && names("Command")) {
        return found;
    }
    for (n, line) in lines.iter().enumerate() {
        if tests[n] {
            continue;
        }
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        let named = FORBIDDEN.iter().find(|p| code.contains(**p)).copied();
        let Some(pattern) = named.or(stream_of_a_file(code).then_some("a file as a stream")) else {
            continue;
        };
        let first = statement(&lines, n);
        // a reply of the network has a status too
        let of_a_command = |l: &&str| l.to_lowercase().contains("command") || l.contains("cmd");
        if pattern == ".status()" && !lines[first..=n].iter().any(of_a_command) {
            continue;
        }
        let above = lines[..first].iter().rev().take_while(|l| l.trim_start().starts_with("//"));
        if lines[first..=n].iter().chain(above).any(|l| l.contains("child-guard:")) {
            continue;
        }
        found.push((n + 1, pattern));
    }
    found
}

#[test]
fn every_program_is_started_through_this_crate() {
    let crates = test_paths::package_dir().join("..");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&crates).expect("crates folder").flatten() {
        if !OUTSIDE.iter().any(|name| entry.file_name() == *name) {
            rust_files(&entry.path().join("src"), &mut files);
        }
    }
    assert!(files.len() > 100, "the crates' sources were not found");
    let mut around = Vec::new();
    for path in &files {
        let source = std::fs::read_to_string(path).expect("source");
        for (line, pattern) in found(&source) {
            around.push(format!("{}:{line}: {pattern}", path.display()));
        }
    }
    assert!(
        around.is_empty(),
        "start programs with aurora_child::spawn, status or output (on Linux a program started directly \
         can hang while an AMD graphics card is busy), or mark a reviewed exception with \
         `// child-guard: <reason>`:\n{}",
        around.join("\n")
    );
}

#[test]
fn the_guard_sees_the_calls_and_the_exceptions() {
    let uses = "use std::process::Command;\n";
    let unrelated = found;
    let found = |code: &str| {
        let calls = found(&format!("{uses}{code}"));
        calls.into_iter().map(|(line, pattern)| (line - 1, pattern)).collect::<Vec<_>>()
    };
    let chain = "fn a() {\n    let run = Command::new(\"a\")\n        .arg(\"b\")\n        .status();\n}\n";
    assert_eq!(found(chain), [(4, ".status()")]);
    let long = "fn a() {\n    let run = Command::new(\"a\")\n        .args([\n            \"b\",\n        ])\n        .status();\n}\n";
    assert_eq!(found(long), [(6, ".status()")]);
    assert_eq!(found("let child = command.spawn()?;"), [(1, ".spawn()")]);
    assert_eq!(found("let run = cmd.status()?;"), [(1, ".status()")]);
    assert_eq!(found("cmd.stdout(file);"), [(1, "a file as a stream")]);
    assert_eq!(found("cmd.stdout(file).stderr(Stdio::null());"), [(1, "a file as a stream")]);
    assert_eq!(
        found("cmd.stdin(other.stdout.take()?).stdout(Stdio::null());"),
        [(1, "a file as a stream")]
    );
    assert_eq!(found("cmd.stdin(Stdio::null()).stdout(Stdio::piped());"), []);
    assert_eq!(found("cmd.stdout(Stdio::from(file));"), [(1, "Stdio::from(")]);
    // a thread, a reply of the network, a comment, the helper itself
    let free = "builder.spawn(move || {});\nlet s = reply.status();\n// command.spawn()\naurora_child::spawn(&mut command)?;\n";
    assert_eq!(found(free), []);
    let marked = "// child-guard: macOS only\nlet child = Command::new(\"a\")\n    .spawn();\n";
    assert_eq!(found(marked), []);
    assert_eq!(unrelated("self.spawn();"), []);
    // the tests are free, the code after them is not
    let tests = "#[cfg(test)]\nmod more_tests;\n#[cfg(test)]\nmod tests {\n    fn a() { command.spawn(); }\n}\ncommand.spawn();\n";
    assert_eq!(found(tests), [(7, ".spawn()")]);
    // a test that starts one says nothing about the code before it
    let sizes = "let size = quality.output();\n";
    let started = "#[cfg(test)]\nmod tests {\n    fn a() { std::process::Command::new(\"a\").output(); }\n}\n";
    assert_eq!(unrelated(&format!("{sizes}{started}")), []);
    let used = "let run = std::process::Command::new(\"a\").output();\n";
    assert_eq!(unrelated(&format!("{used}{started}")), [(1, ".output()")]);
}
