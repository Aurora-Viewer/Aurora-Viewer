//! macOS: a start that shows no window says in the log where it stands.
//!
//! The stacks of `watchdog` are Windows' and Linux's. On a Mac a start held
//! before its window left a log that merely stopped: the merge queue's demo
//! did twice on 2026-12-25, after the emoji font and before the graphics
//! card, for the 15 minutes its step is given. macOS has a tool that reads
//! another process' stacks, `sample`: it is asked once, and the main
//! thread's calls go to the log. It refuses a signed release without
//! Apple's debugging right: the log then says so, with the renderer's step.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The most lines of the call graph written to the log (`main_thread`).
const LINES: usize = 120;
/// How long `sample` is given: it reads for a second, then finds the names.
#[cfg(target_os = "macos")]
const TOOL_WAIT: Duration = Duration::from_secs(60);

/// Watches this start from a thread of its own, until `shown`.
#[cfg(target_os = "macos")]
pub fn watch(dir: &Path, after: Duration, shown: fn() -> bool) {
    // beside the sessions, under one name: what a viewer ended while the
    // tool wrote it left there goes at the next start
    let file = dir.with_file_name("start-sample.txt");
    let _ = std::fs::remove_file(&file);
    let watch = move || {
        if !held(after, Duration::from_secs(1), shown) {
            return;
        }
        let progress = aurora_render::start_progress::snapshot();
        log::warn!(
            "startup: no window after {} s (renderer's step {:?}, {} pipelines made)",
            after.as_secs(),
            progress.phase,
            progress.pipelines
        );
        match sample(Path::new("/usr/bin/sample"), &file, TOOL_WAIT) {
            Ok(calls) => log::warn!("startup: the main thread's calls:\n{calls}"),
            Err(e) => log::warn!("startup: the main thread's calls could not be read: {e}"),
        }
        let _ = std::fs::remove_file(&file);
    };
    if let Err(e) = std::thread::Builder::new().name("aurora-start-watch".into()).spawn(watch) {
        log::warn!("startup watch not started: {e}");
    }
}

/// Waits for the window, at most `after`: whether it still is not there.
fn held(after: Duration, tick: Duration, shown: impl Fn() -> bool) -> bool {
    let since = Instant::now();
    while !shown() {
        if since.elapsed() >= after {
            return true;
        }
        std::thread::sleep(tick);
    }
    false
}

/// The main thread's calls, read by `tool` through `file`. The tool is
/// ended after `wait`: it may itself wait for what holds the viewer.
fn sample(tool: &Path, file: &Path, wait: Duration) -> Result<String, String> {
    // child-guard: macOS only
    let mut child = Command::new(tool)
        .arg(std::process::id().to_string())
        .args(["1", "-file"])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let since = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if since.elapsed() < wait => std::thread::sleep(Duration::from_millis(100)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match other {
                    Err(e) => e.to_string(),
                    _ => format!("no answer in {} s", wait.as_secs()),
                });
            }
        }
    };
    if !status.success() {
        return Err(status.to_string());
    }
    let report = std::fs::read(file).map_err(|e| e.to_string())?;
    main_thread(&String::from_utf8_lossy(&report)).ok_or_else(|| "no call graph in the report".into())
}

/// The first thread of a report's call graph, which is the main one. Past
/// [`LINES`], only its first branch, the one it was seen in most, and of
/// that one its end: the call the thread is held in. The report's head,
/// with the paths of the user's folders, is left out.
fn main_thread(report: &str) -> Option<String> {
    let mut lines = report
        .lines()
        .skip_while(|line| !line.starts_with("Call graph:"))
        .skip(1)
        .skip_while(|line| !line.contains("Thread_"));
    let first = lines.next()?;
    let mut calls: Vec<&str> = lines
        .take_while(|line| !line.trim().is_empty() && !line.contains(" Thread_"))
        .collect();
    if calls.len() >= LINES {
        // (a call stands further right than its caller)
        let column = |line: &str| line.find(|c: char| c.is_ascii_digit());
        let end = calls.windows(2).position(|pair| column(pair[1]) <= column(pair[0]));
        calls.truncate(end.map_or(calls.len(), |at| at + 1));
        calls.drain(..calls.len().saturating_sub(LINES - 1));
    }
    Some(std::iter::once(first).chain(calls).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "Analysis of sampling aurora-viewer (pid 71) every 1 millisecond\n\
        Path:            /Users/someone/aurora-viewer\n\
        \n\
        Call graph:\n\
        \x20   812 Thread_1201   DispatchQueue_1: com.apple.main-thread  (serial)\n\
        \x20   + 812 start  (in dyld) + 6992  [0x1]\n\
        \x20   +   812 mach_msg2_trap  (in libsystem_kernel.dylib) + 8  [0x2]\n\
        \x20   812 Thread_1207: aurora-splash\n\
        \x20     812 __semwait_signal  (in libsystem_kernel.dylib) + 8  [0x3]\n\
        \n\
        Binary Images:\n";

    #[test]
    fn only_the_main_threads_calls_are_kept() {
        let calls = main_thread(REPORT).unwrap();
        assert_eq!(calls.lines().count(), 3, "{calls}");
        assert!(calls.contains("main-thread") && calls.contains("mach_msg2_trap"));
        for other in ["aurora-splash", "__semwait_signal", "/Users/", "Binary Images"] {
            assert!(!calls.contains(other), "{other}");
        }
        assert_eq!(main_thread("Path: /Users/someone\n"), None);
        assert_eq!(main_thread("Call graph:\n\nBinary Images:\n"), None);
    }

    #[test]
    fn a_deep_call_graph_keeps_the_call_it_is_held_in() {
        let deep = |calls: usize| -> String {
            (0..calls)
                .map(|depth| format!("    + {}9 call_{depth}\n", " ".repeat(depth)))
                .collect()
        };
        let report = |branches: &str| format!("Call graph:\n    9 Thread_1\n{branches}\nBinary Images:\n");
        // short: all of it, whatever its branches
        let calls = main_thread(&report(&format!("{}    + 1 other\n", deep(10)))).unwrap();
        assert_eq!(calls.lines().count(), 12);
        // too long: the end of the first branch
        let calls = main_thread(&report(&format!("{}    + 1 other\n", deep(LINES * 2)))).unwrap();
        assert_eq!(calls.lines().count(), LINES);
        assert!(
            calls.starts_with("    9 Thread_1") && calls.ends_with(&format!("call_{}", LINES * 2 - 1)),
            "{calls}"
        );
        // many short branches: the first one alone
        let calls = main_thread(&report(&deep(3).repeat(LINES))).unwrap();
        assert_eq!(calls.lines().count(), 4, "{calls}");
    }

    #[test]
    fn a_window_shown_in_time_ends_the_watch() {
        let tick = Duration::from_millis(1);
        assert!(!held(Duration::ZERO, tick, || true));
        assert!(held(Duration::from_millis(5), tick, || false));
        let asked = std::cell::Cell::new(0);
        let third = || asked.replace(asked.get() + 1) == 2;
        assert!(!held(Duration::from_secs(60), tick, third));
    }

    #[test]
    fn a_missing_tool_is_an_error_not_a_panic() {
        let nowhere = std::env::temp_dir().join("aurora-no-such-tool");
        assert!(sample(&nowhere, &nowhere, Duration::from_secs(1)).is_err());
    }
}
