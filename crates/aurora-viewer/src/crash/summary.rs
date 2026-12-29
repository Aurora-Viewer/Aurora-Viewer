//! Public text of a crash report, built from the stopped session's files.
//! It is meant for a public GitHub issue, so only values of a known shape
//! are copied: module + offset frames, module identities, a source location,
//! the number of an OS error a panic's message names and the closed log
//! vocabulary of `privacy.rs`. Raw addresses, the text of panic messages,
//! paths and the log itself stay in the local session folder.
//! Headings and values stay in English for the repository's triage workflow.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::LOSS_CHAIN_S;
use super::native::{WALK_STARTED, WalkEnd};

/// Recognised by the repository's crash triage.
pub const MARKER: &str = "<!-- aurora-crash v1 -->";
const MAX_FRAMES: usize = 40;
const LOG_HEAD: u64 = 64 * 1024;
const LOG_TAIL: u64 = 256 * 1024;

pub struct Summary {
    pub title: String,
    pub body: String,
    /// The graphics card and its driver, as the report gives them.
    pub gpu: Option<String>,
}

pub fn build(record: &super::Record, dir: &Path) -> Summary {
    build_at(record, dir, super::native::boot_unix())
}

/// A session the watcher did not see end (it stopped with the viewer)
/// followed this soon by a start of Windows went down with the system.
pub(super) const RESTART_WINDOW: u64 = 180;

/// A freeze the window came out of this soon before the end (s) is named in
/// the Window row; an older one is past history. The real reports that
/// showed it logged the window answering again 1 to 12 s before their last
/// log line, so at least that long before the end.
const LATE_FREEZE: u64 = 60;

/// The Startup step row, from the watchdog's note of how far the start
/// went (`start_step`, `start_pipelines`, `watchdog::start_lines`): fixed
/// words only, a value of another shape tells nothing.
fn start_step(step: Option<&str>, pipelines: Option<&str>) -> Option<String> {
    let made = pipelines.and_then(|pipelines| {
        let (made, expected) = pipelines.split_once('/')?;
        Some((made.parse::<u32>().ok()?, expected.parse::<u32>().ok()?))
    });
    Some(match step? {
        "starting" => "before the renderer".to_owned(),
        "gpu-device" => "opening the graphics card".to_owned(),
        "pipelines" => match made {
            // the count expected is the last start's on this card
            Some((made, expected)) => format!("making the render pipelines ({made} of about {expected})"),
            None => "making the render pipelines".to_owned(),
        },
        "ready" => "renderer ready, no frame shown yet".to_owned(),
        _ => return None,
    })
}

/// A state row's value as the report shows it.
fn shown(key: &str, value: String) -> String {
    if key == "loss_cause" && value == "other" {
        "unexpected Vulkan result (code not kept by wgpu-hal)".to_owned()
    } else if key == "meshes" && value == "unknown" {
        "not counted yet".to_owned()
    } else {
        value
    }
}

fn build_at(record: &super::Record, dir: &Path, boot_unix: Option<u64>) -> Summary {
    let text = |name: &str| super::read_limited(&dir.join(name), super::MAX_TRACE).unwrap_or_default();
    let (native_text, panic, freeze_text) = (text("native.txt"), text("panic.txt"), text("freeze.txt"));
    let native = (!native_text.trim().is_empty()).then(|| Stack::parse(&native_text));
    let freeze = threads(&freeze_text);
    // the last freeze the window came out of, shown only when Windows ended
    // the window soon after (the Window row) and only for the freeze that
    // row tells (its number in the session), with no later one begun
    let answered_text = text(super::watchdog::FREEZE_ANSWERED);
    let answered_freeze = threads(&answered_text);
    let stall_text = text("gpu-stall.txt");
    let stall = threads(&stall_text);
    // a start that showed no window, given only when the window was never
    // shown (the Window row)
    let start = threads(&text(super::watchdog::START_STACKS));
    let location = panic.lines().next().and_then(panic_location);
    let os_error = panic_os_error(&panic);
    let alive = super::watchdog::read_alive(dir);
    let value = |key: &str| alive.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    // The state at the loss that began the last run of losses, when the
    // session ended on a loss: after a recovery `alive.txt` follows the new
    // renderer (the safe graphics level after a second loss), and its
    // preset and effects would describe the recovery, not the loss (#2968).
    // A session that ended otherwise (a panic hours after a recovered loss)
    // keeps its own last state. Told by `gpu-lost.txt`, written at once on
    // the closing path and again at exit: `alive.txt` follows every 5 s
    // (never on macOS), so a viewer closed sooner leaves the recovery's.
    let ended_lost = dir.join("gpu-lost.txt").exists();
    let at_loss = if ended_lost {
        super::watchdog::read_state_at_loss(dir)
    } else {
        Vec::new()
    };
    let loss_value = |key: &str| {
        if at_loss.is_empty() {
            value(key)
        } else {
            at_loss.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
        }
    };
    let number = |key: &str| value(key).and_then(|v| v.parse::<u64>().ok());
    let stopped = super::read_limited(&dir.join("stopped-unix.txt"), 32)
        .ok()
        .and_then(|stopped| stopped.trim().parse::<u64>().ok());
    let exit_code = super::read_limited(&dir.join("exit-code.txt"), 32)
        .ok()
        .and_then(|code| code.trim().strip_prefix("0x").and_then(hex32));
    // A failed allocation counts only when the process then failed fast (or
    // nobody saw how it ended): one that was handled leaves a note too.
    // Nor does one before the window was given up, which ended the session.
    let window_refused = super::ended_window_refused(dir);
    let oom = out_of_memory(&text("oom.txt")).filter(|_| !window_refused && matches!(exit_code, None | Some(FAST_FAIL)));
    let (reason, title_reason) = if !panic.trim().is_empty() {
        ("Rust panic".to_owned(), "Rust panic".to_owned())
    } else if let Some((size, ..)) = &oom {
        (format!("Out of memory ({size} bytes)"), "out of memory".to_owned())
    } else if let Some(code) = native_text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("Native exception 0x"))
        .and_then(hex32)
    {
        (format!("Native exception 0x{code:08X}"), format!("native exception 0x{code:08X}"))
    } else if let Some((number, name)) = native_text.lines().next().and_then(native_signal) {
        (format!("Native signal {name} ({number})"), format!("native signal {name}"))
    } else if window_refused {
        (
            "Window refused by the graphics driver".to_owned(),
            "window refused by the graphics driver".to_owned(),
        )
    } else if dir.join("failure.txt").exists() {
        // Its text is an error chain with paths: the kind alone is public.
        (
            "Startup or event loop failure".to_owned(),
            "startup or event loop failure".to_owned(),
        )
    } else if text("gpu-lost.txt").trim() == super::GPU_LOST_AT_START {
        // Before the first frame (app.rs): never a driver reset of a session
        // under load, whatever the rest of the report looks like.
        ("GPU device lost at startup".to_owned(), "GPU device lost at startup".to_owned())
    } else if dir.join("gpu-lost.txt").exists() {
        // The viewer closed itself after the device loss (app/gpu_stall.rs).
        ("GPU device lost".to_owned(), "GPU device lost".to_owned())
    } else if !stall.is_empty() {
        // The GPU still had a frame when the session ended (the window
        // answered, the user closed it from the notice or by other means).
        ("GPU not responding".to_owned(), "GPU not responding".to_owned())
    } else if !freeze.is_empty() {
        // The window was still not answering when the session ended.
        ("Freeze".to_owned(), "freeze".to_owned())
    } else {
        ("Unexpected shutdown".to_owned(), "unexpected shutdown".to_owned())
    };
    let at = match (&location, native.as_ref().and_then(|stack| stack.fault.clone())) {
        (Some(location), _) => format!(" at {location}"),
        (None, Some(fault)) => format!(" at {fault}"),
        _ => String::new(),
    };
    let version = token(&record.version, 40);
    let title = format!("Crash: {title_reason}{at} ({version})");

    // `alive.txt` was last written up to 5 s before that request gave up, or
    // after it when it was handled: the counts only grow, the highest are the
    // last (a panic comes first: that request was then handled, long before
    // maybe)
    let count = |counts: &str| counts.split('/').map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    let refused = oom
        .as_ref()
        .filter(|_| panic.trim().is_empty())
        .and_then(|(_, waited, _)| waited.clone());
    let value = |key: &str| {
        refused
            .as_ref()
            .filter(|_| key == "memory_refused")
            .map(|(_, counts)| counts.as_str())
            .filter(|counts| count(counts) >= value(key).and_then(count))
            .or_else(|| value(key))
    };
    let mut rows = vec![("Version", version), ("Build", token(&record.profile, 16))];
    if !record.commit.is_empty() {
        rows.insert(1, ("Commit", token(&record.commit, 40)));
    }
    rows.push(("Crash", reason));
    if let Some((ms, _)) = &refused {
        rows.push(("Waited for that memory (ms)", ms.to_string()));
    }
    if let Some(thread) = super::read_limited(&dir.join("thread.txt"), 64)
        .ok()
        .and_then(|name| super::threads::published_name(&name))
    {
        rows.push(("Thread", format!("{thread} (the session was ended)")));
    }
    if let Some(code) = exit_code {
        let known = exit_code_name(code).map(|name| format!(" ({name})")).unwrap_or_default();
        rows.push(("Exit code", format!("0x{code:08X}{known}")));
    }
    // Without the watcher's word, the last sign of life stands for the end.
    let tick = number("tick");
    // An `alive.txt` emptied by a system that stopped at once still has its
    // date: without it, a Windows restart would never be told (#3056).
    let seen = tick.or_else(|| super::watchdog::alive_written(dir));
    let end = stopped.or(seen);
    if let Some(duration) = end.and_then(|end| end.checked_sub(record.started_unix)) {
        let approximate = if stopped.is_none() { " (last sign of life)" } else { "" };
        rows.push(("Session duration", format!("{duration} s{approximate}")));
    }
    if stopped.is_none() {
        // The crashed session's system, as the System row names it.
        let windows = if record.os.is_empty() {
            cfg!(windows)
        } else {
            // `std::env::consts::OS` ("windows") when sysinfo names none.
            record.os.get(..7).is_some_and(|os| os.eq_ignore_ascii_case("windows"))
        };
        let end = oom_kill_end(&text(super::os_events::OOM_KILL)).unwrap_or_else(|| unseen_end(seen, boot_unix, windows));
        rows.push(("End of session", end.to_owned()));
    }
    // `freeze.txt` is the watchdog's word that the window was frozen at the
    // end; it answers for 5 s more than its last `responsive`, itself up to
    // 5 s older than the end of the session. A freeze the window came out
    // of shortly before the end is told too: Windows ends a window it took
    // for hung even after it answers again (0xCFFFFFFF; #4553, #5262, #5278
    // logged the window answering again 1 to 12 s before their last log
    // line, so at least that long before the end, and read "answering until
    // the end"). An `answered_at` after
    // the end (the clock stepped back) tells nothing.
    // The wording starts with "answering" so crash triage keeps such a
    // report in its "window answering" group.
    // with its stacks: they show what held the window (#5718)
    let mut answered_late = false;
    let mut never_shown = false;
    if let (Some(end), Some(_)) = (end, tick) {
        let answered = number("answered_at").zip(number("answered_after_s"));
        let window = match number("responsive") {
            Some(at) if !freeze.is_empty() => format!(
                "not answering for the last {} s",
                end.saturating_sub(at) + super::watchdog::HUNG_AFTER
            ),
            Some(_) => match answered {
                Some((at, after_s)) if end.checked_sub(at).is_some_and(|ago| ago <= LATE_FREEZE) => {
                    answered_late = true;
                    format!(
                        "answering again {} s before the end, after not answering for about {after_s} s",
                        end - at
                    )
                }
                _ => "answering until the end".to_owned(),
            },
            None => "never shown".to_owned(),
        };
        never_shown = window == "never shown";
        rows.push(("Window", window));
        // where a start that never showed its window stood (#3351, #5923)
        if never_shown && let Some(step) = start_step(value("start_step"), value("start_pipelines")) {
            rows.push(("Startup step", step));
        }
    }
    // What Windows recorded of the end (crash/windows_end.rs): how a boot
    // that ended under the session stopped, the fault of a fast fail no
    // handler of the viewer saw, the hang Windows ended it for.
    rows.extend(super::windows_end::rows(&text(super::windows_end::FILE)));
    if !record.os.is_empty() {
        rows.push(("System", label(&record.os, 120)));
    }
    if !record.cpu.is_empty() {
        rows.push(("CPU", cpu_label(&record.cpu)));
    }
    if record.pc_ram_mb > 0 {
        rows.push(("PC memory total (MB)", record.pc_ram_mb.to_string()));
    }
    let (head, tail) = log(&dir.join("session.log"));
    let gpu_error_ring = gpu_error_ring(&tail, stopped.or(tick));
    if !gpu_error_ring.is_empty() {
        let _ = std::fs::write(dir.join("gpu-errors-private.txt"), gpu_error_ring.join("\n\n"));
    }
    let gpu = gpu_in(&head).map(|gpu| label(gpu, 160));
    if let Some(gpu) = &gpu {
        rows.push(("GPU", gpu.clone()));
    }
    let notice = gpu_notice_in(&head);
    // no GPU drew at the start: the CPU did (#3740); its line names the card
    // and the error, longer than the other notices
    let software = notice.is_some_and(|notice| notice.starts_with(aurora_render::adapter_choice::SOFTWARE_LOG));
    if let Some(notice) = notice {
        // the software renderer's line without a driver's error text nor
        // the name asked for, which stay in the session log
        let public = aurora_render::adapter_choice::public_line(notice);
        rows.push((
            "GPU notice",
            label(public.as_deref().unwrap_or(notice), if software { 320 } else { 160 }),
        ));
    }
    if let Some(descriptors) = logged(&head, "] GPU descriptors: ") {
        rows.push(("GPU descriptors", label(descriptors, 160)));
    }
    // aurora-render's device lost callback (main_thread.rs).
    if device_lost_in(&tail) {
        rows.push(("GPU device lost", "yes (driver reset or GPU removed)".into()));
        // the work the GPU had in hand: a hang or a fault (aurora-render
        // device_lost.rs), rebuilt from the renderer's own lines: the loss
        // that began the end of the session, then the recoveries' losses
        if let Some((first, later)) = gpu_work_in(&tail) {
            rows.push(("GPU work at the loss", first));
            if let Some(later) = later {
                rows.push(("GPU work at the later losses", later));
            }
        }
        // an open-file limit reached looks like video memory out (#2970)
        if let Some(open) = open_files_in(&tail) {
            rows.push(("Open files at the loss", open));
        }
    }
    // the driver's own report of the loss (aurora-render gpu_diagnostics),
    // rebuilt from its numbers: its addresses and texts stay on the PC
    if let Some(fault) = aurora_render::gpu_diagnostics::Report::decode_public(&text(super::GPU_FAULT))
        && (fault.after_loss() || device_lost_in(&tail) || dir.join("gpu-lost.txt").exists())
    {
        rows.push(("Driver fault report", fault.text_at_known_loss()));
        // the pass the GPU stopped in, where the markers were on
        // (AURORA_GPU_MARKERS=1, or a loss before this one): a word of a
        // fixed list; at the first loss of the session, as the driver's
        // report (the GPU work row's can be a later one)
        if let Some(pass) = fault.pass_text_at_known_loss() {
            rows.push(("GPU pass at the first loss", pass));
        }
    }
    // a loss after it: the markers turn themselves on after the first, so
    // this row without the one above says that they were off then
    if let Some(later) = aurora_render::gpu_diagnostics::LaterLoss::decode_public(&text(super::GPU_FAULT_LATER)) {
        rows.push(("GPU pass at a later loss", later.text()));
    }
    // of a session closed normally after its loss, which had no report
    if let Some(pass) = super::gpu_pass_kept::row(dir, super::unix_now()) {
        rows.push(("GPU pass in another session", pass));
    }
    let has_gpu_trouble = dir.join("gpu-lost.txt").exists()
        || dir.join("gpu-stall.txt").exists()
        || !stall.is_empty()
        || value("loss_reason").is_some()
        || value("loss_cause").is_some();
    // Head and tail both: in a long session the first errors, usually the
    // cause, are only in the head. On a GPU loss "none" says something too:
    // the device was lost without an error of wgpu's own before it (#2497).
    if let Some(errors) = gpu_errors_in(&head, &tail) {
        rows.push(("GPU errors", errors));
    } else if has_gpu_trouble {
        rows.push(("GPU errors", "none in the retained session log".into()));
    }
    if has_gpu_trouble {
        // at the loss that began the last run of losses, as the GPU work row
        let risk = risk_factors(
            loss_value("effects"),
            loss_value("session_s").and_then(|v| v.parse().ok()),
            loss_value("vram_mb").and_then(vram_headroom),
            loss_value("region_s").and_then(|v| v.parse().ok()),
            // the same filter as the Last state rows: a value the watchdog
            // wrote is published only in a known shape
            loss_value("preset").and_then(state_value).as_deref(),
            gpu.as_deref().and_then(|gpu| driver_version(gpu, installed_driver_in(&head))),
            !text("overlay-hooks.txt").trim().is_empty(),
        );
        // right under the crash's kind, whichever rows come before it
        let at = rows.iter().position(|(field, _)| *field == "Crash").map_or(rows.len(), |i| i + 1);
        rows.insert(at, ("Risk factors", risk));
    }
    // the photo under way or just ended, at the loss or at the end
    rows.extend(super::photo::rows(dir, ended_lost, end));
    if let Some(seconds) = stall_text.lines().next().and_then(|line| {
        line.strip_prefix("GPU stall: no frame for ")?
            .strip_suffix(" s")?
            .parse::<u64>()
            .ok()
    }) {
        // the header's lines, before the stacks
        let header = || stall_text.lines().skip(1).take_while(|line| !line.starts_with("Thread: "));
        // the render thread's setup inside the hold (DLSS's start after a
        // driver update); plain words only, the session folder being local
        // data and the summary published
        let setup = header()
            .find_map(|line| line.strip_prefix("In setup: "))
            .filter(|setup| setup.len() <= 120 && setup.chars().all(|c| c.is_ascii_alphanumeric() || " ',()_.-".contains(c)))
            .map(|setup| format!("; the render thread's setup: {setup}"))
            .unwrap_or_default();
        // the renderer drawing at the stall, not the start's: a reset may
        // have moved it to or from the CPU (#3740)
        let software = header().any(|line| line == super::watchdog::STALL_SOFTWARE);
        rows.push((
            "GPU not responding",
            if software {
                format!("noticed after {seconds} s, the window still answering{setup}; no GPU hung: the CPU was drawing the frames (software renderer)")
            } else {
                format!("noticed after {seconds} s (how long the GPU hung is unknown), the window still answering{setup}")
            },
        ));
    }
    if let Some(recoveries) = gpu_recoveries(&text("gpu-recoveries.txt"), record.started_unix) {
        rows.push(("GPU recoveries", recoveries));
    }
    if let Some(failed) = gpu_restart_failures(&text("gpu-restart-failed.txt"), record.started_unix) {
        rows.push(("Renderer restarts that failed", failed));
    }
    // A row only when it has something to say: the hooks seen, the layers
    // listed, a runtime loaded. The snapshot at the loss is written on a
    // loss only (Windows), so its row says "none" when no hook was loaded.
    if let Some(hooks) = overlay_hooks(&text("overlay-hooks.txt")) {
        rows.push(("Overlay hooks", hooks));
    }
    if dir.join("overlay-hooks-loss.txt").exists() {
        let at_loss = overlay_hooks(&text("overlay-hooks-loss.txt")).unwrap_or_else(|| "none loaded".into());
        rows.push(("Overlay hooks at GPU loss", at_loss));
    }
    if let Some(layers) = vulkan_layers(&text("vulkan-layers.txt")) {
        rows.push(("Vulkan layers installed", layers));
        // eligible: not turned off by their variable or the loader's filter,
        // which does not prove the instance enabled them
        if let Some(eligible) = super::read_limited(&dir.join("vulkan-layers-eligible.txt"), 900)
            .ok()
            .filter(|names| !names.trim().is_empty())
            .and_then(|names| vulkan_layers(&names))
        {
            rows.push(("Vulkan layers eligible (known ones)", eligible));
        }
    }
    // Collected for every crash; shown on a GPU loss or stall, or when the
    // OS recorded something in the window.
    let os_events = text("os-gpu-events.txt");
    if has_gpu_trouble || !os_events.trim().is_empty() {
        let os_status = super::read_limited(&dir.join("os-gpu-events.status"), 256)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| os_gpu_status_known(s));
        rows.push((
            "OS GPU reset records",
            os_status
                .map(|status| os_gpu_event_summary(&status, &os_events))
                .unwrap_or_else(|| "not collected: operating system collection unavailable".into()),
        ));
    }
    if let Some(xr) = xr_runtime_in(&head, &tail) {
        rows.push(("XR runtime", xr));
        // only beside a runtime the log names: most sessions never open OpenXR
        if let Some(layers) = crate::openxr_layers::kept_out_in(&head) {
            rows.push(("OpenXR layers kept out", layers));
        }
    }
    // The panic's own stack when there is one, else the exception's, else
    // the render thread's held in the GPU, else the frozen threads' (the
    // main thread's first: the one the triage reads), else those of a
    // start that never showed its window, else those of the freeze the
    // window came out of just before Windows ended it.
    let panic = (!panic.trim().is_empty()).then(|| Stack::parse(&panic));
    let oom = oom.map(|(_, _, stack)| stack);
    let fault_stack = panic.or(oom).or(native);
    // A walk cut short before its first frame has nothing to show, but
    // still says so when no thread's stack takes its place.
    let fault_walk = fault_stack.as_ref().map_or(Walk::Unknown, |stack| stack.walk);
    let mut from_answered = false;
    let mut from_start = false;
    let stacks: Vec<(Option<&str>, Stack)> = match fault_stack.filter(|stack| !stack.frames.is_empty()) {
        Some(stack) => vec![(None, stack)],
        None => {
            let threads = if !stall.is_empty() {
                stall
            // (no freeze at the end, even one whose stacks could not be read)
            } else if freeze_text.trim().is_empty() && never_shown {
                // the start's, which ends where the window never showed
                from_start = !start.is_empty();
                start
            // only with no live freeze nor stall, even one whose stacks
            // could not be read (its file holds its header then), and
            // for the freeze the Window row tells, by its number, while no
            // later one began: an earlier one's, left by a viewer ended
            // between the two files or by a file that could not be
            // replaced or removed, never shows as a later one's
            } else if freeze_text.trim().is_empty()
                && stall_text.trim().is_empty()
                && answered_late
                && number("answered_freeze").is_some_and(|id| {
                    super::watchdog::freezes_begun(dir) == Some(id) && super::watchdog::freeze_number(&answered_text) == Some(id)
                })
            {
                from_answered = !answered_freeze.is_empty();
                answered_freeze
            } else {
                freeze
            };
            threads
                .into_iter()
                .enumerate()
                .map(|(i, (name, stack))| ((i > 0).then_some(name), stack))
                .collect()
        }
    };
    // How the walk of the first stack, the one the triage signs, ended.
    if let Some(walk) = walk_row(stacks.first().map_or(fault_walk, |(_, stack)| stack.walk)) {
        rows.push(("Stack walk", walk.into()));
    }
    if record.demo {
        rows.push(("Demo session", "yes".into()));
    }

    let mut body = format!(
        "{MARKER}\nSent from the crash window of Aurora Viewer. Raw addresses, the text of messages, paths and the log stay on the tester's PC.\n\n| Field | Value |\n|---|---|\n"
    );
    for (field, value) in rows {
        body.push_str(&format!("| {field} | {value} |\n"));
    }
    if location.is_some() || os_error.is_some() {
        body.push_str("\n### Rust panic\n\n");
    }
    if let Some(location) = &location {
        body.push_str(&format!("Location: `{location}`\n"));
    }
    if let Some(code) = os_error {
        body.push_str(&format!("OS error: `{}`\n", os_error_text(code)));
    }
    let mut modules: Vec<&String> = Vec::new();
    for (name, stack) in &stacks {
        match name {
            Some(name) => body.push_str(&format!("\n### Stack ({name} thread)\n\n```text\n")),
            // the crash stays an unexpected shutdown: the stacks are what
            // held the window, not where the process ended
            None if from_answered => {
                body.push_str("\n### Stack\n\nAt the freeze the window came out of before the end (Window row): what held it.\n\n```text\n")
            }
            None if from_start => {
                body.push_str("\n### Stack\n\nWhere the start stood, the window never shown (Startup step row).\n\n```text\n")
            }
            None => body.push_str("\n### Stack\n\n```text\n"),
        }
        for (index, frame) in stack.trimmed().iter().enumerate() {
            body.push_str(&format!("{index:02} {frame}\n"));
        }
        body.push_str("```\n");
        for module in &stack.modules {
            if !modules.contains(&module) {
                modules.push(module);
            }
        }
    }
    if !modules.is_empty() {
        body.push_str("\n### Modules\n\n```text\n");
        for module in modules {
            body.push_str(module);
            body.push('\n');
        }
        body.push_str("```\n");
    }
    let state: Vec<_> = STATE_ROWS
        .iter()
        .filter_map(|&(key, label)| value(key).and_then(state_value).map(|v| (label, shown(key, v))))
        .collect();
    if !state.is_empty() {
        body.push_str("\n### Last state\n\nNoted by the viewer every few seconds.\n\n| | |\n|---|---|\n");
        for (label, value) in state {
            body.push_str(&format!("| {label} | {value} |\n"));
        }
    }
    // what differed at the loss that began the end of the session, the
    // same keys and filter as the Last state
    let differed: Vec<_> = STATE_ROWS
        .iter()
        .filter_map(|&(key, label)| {
            let then = at_loss.iter().find(|(k, _)| k == key).and_then(|(_, v)| state_value(v))?;
            (value(key).and_then(state_value).as_deref() != Some(then.as_str())).then(|| (label, shown(key, then)))
        })
        .collect();
    if !differed.is_empty() {
        body.push_str(
            "\n### State at the GPU loss\n\nAt the loss that began the last run of losses, where it differs from the Last state, \
             which is noted every few seconds and, after a recovery, follows the new renderer (the safe graphics level \
             after a second loss).\n\n| | |\n|---|---|\n",
        );
        for (label, value) in differed {
            body.push_str(&format!("| {label} | {value} |\n"));
        }
    }
    let excerpt = super::privacy::excerpt(&tail);
    if !excerpt.is_empty() {
        body.push_str(&format!(
            "\n### Recent warnings and errors\n\nTime before the end of the log, level, Rust module and kind; the messages stay on the tester's PC.\n\n```text\n{excerpt}\n```\n"
        ));
    }
    Summary { title, body, gpu }
}

/// Public OS evidence uses fixed labels. Raw Linux kernel messages and local
/// Windows details remain in the crash folder.
fn os_gpu_event_summary(status: &str, events: &str) -> String {
    let mut labels = Vec::new();
    for line in events.lines().take(60) {
        let lower = line.to_ascii_lowercase();
        if let Some(timestamp) = line.strip_prefix("Display 4101 at ") {
            if let Ok(timestamp) = chrono::DateTime::parse_from_rfc3339(timestamp) {
                labels.push(format!("Display 4101 at {}", timestamp.to_rfc3339()));
            }
        } else if let Some(rest) = line.strip_prefix("LiveKernelEvent ") {
            if let Some((code, timestamp)) = rest.split_once(" at ")
                && matches!(code, "141" | "117" | "1a8")
                && let Ok(timestamp) = chrono::DateTime::parse_from_rfc3339(timestamp)
            {
                labels.push(format!("LiveKernelEvent {code} at {}", timestamp.to_rfc3339()));
            }
        } else {
            // whole words for the short ones and the events: "xe" is in
            // "exec", "fault" in "default", "ring" in "string"
            let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
            let word = |w: &str| words.contains(&w);
            let driver = if lower.contains("amdgpu") {
                Some("amdgpu")
            } else if lower.contains("radeon") {
                Some("Radeon")
            } else if lower.contains("nouveau") || lower.contains("nvidia") {
                Some("NVIDIA")
            } else if lower.contains("i915") || word("xe") {
                Some("Intel")
            } else if word("drm") {
                Some("DRM")
            } else if word("gpu") {
                Some("GPU")
            } else {
                None
            };
            let event = if words.iter().any(|w| w.starts_with("timeout") || w.starts_with("timedout")) {
                Some("timeout")
            } else if words.iter().any(|w| w.starts_with("reset")) {
                Some("reset")
            } else if word("fault") || word("faults") {
                Some("fault")
            } else if word("ring") {
                Some("ring")
            } else {
                None
            };
            if let Some(driver) = driver {
                labels.push(match event {
                    Some(event) => format!("{driver} {event}"),
                    None => format!("{driver} GPU event"),
                });
            }
        }
    }
    labels.sort();
    labels.dedup();
    if labels.is_empty() {
        status.to_owned()
    } else {
        format!("{status}; observed: {}", labels.join(", "))
    }
}

fn os_gpu_status_known(status: &str) -> bool {
    status.starts_with("collected:")
        || status.starts_with("collected (partial):")
        || status.starts_with("collected (incomplete):")
        || status.starts_with("not collected:")
}

/// What was stacked up at a GPU loss or stall, from what the report already
/// has: the heavy effects first, then memory headroom, an overlay hook, a
/// region change, the preset, driver and session length. The order is a
/// guess at weight, not a measure, so no High / Medium / Low rating comes
/// with it: a rating would read as a finding, and the high preset alone
/// (contact shadows, GTAO) would rate most reports the same. A rating can
/// come back once crash statistics give the weights.
fn risk_factors(
    effects: Option<&str>,
    uptime: Option<u64>,
    headroom: Option<u8>,
    region_age: Option<u64>,
    preset: Option<&str>,
    driver: Option<String>,
    has_hook: bool,
) -> String {
    let mut factors = Vec::new();
    if let Some(effects) = effects {
        for (needle, label, weight) in [
            ("contact", "contact shadows", 5),
            ("gtao", "GTAO", 5),
            ("ssr", "SSR", 4),
            ("msaa", "MSAA", 3),
            ("projector", "projector shadows", 3),
            ("indirect", "indirect light", 3),
            ("probe", "probes", 2),
        ] {
            if effects.to_ascii_lowercase().contains(needle) {
                factors.push((weight, label.to_owned()));
            }
        }
    }
    if has_hook {
        factors.push((4, "overlay hook recorded".to_owned()));
    }
    if let Some(headroom) = headroom
        && headroom <= 10
    {
        factors.push((5, format!("video-memory headroom {headroom}%")));
    }
    if let Some(seconds) = region_age.filter(|seconds| *seconds <= 60) {
        factors.push((2, format!("region changed {seconds}s before the last state")));
    }
    if let Some(preset) = preset {
        factors.push((1, format!("{preset} preset")));
    }
    if let Some(driver) = driver {
        factors.push((1, driver));
    }
    if let Some(seconds) = uptime {
        factors.push((1, format!("session {seconds}s")));
    }
    if factors.is_empty() {
        return "none known: the graphics state was not noted".into();
    }
    // stable: factors of the same weight keep the order above
    factors.sort_by_key(|factor| std::cmp::Reverse(factor.0));
    format!(
        "{} (not included: 60-second memory minimum, driver age, scene events)",
        factors.into_iter().map(|(_, s)| s).collect::<Vec<_>>().join(" · ")
    )
}

fn vram_headroom(value: &str) -> Option<u8> {
    let (used, budget) = value.split_once('/')?;
    let used = used.parse::<u64>().ok()?;
    let budget = budget.parse::<u64>().ok()?;
    (budget > 0 && used <= budget).then(|| (((budget - used) * 100) / budget).min(100) as u8)
}

/// The GPU's vendor and driver version for the risk factors, from the GPU
/// line; else Windows' version of the driver (`installed`, the driver
/// check's line), which Intel's Vulkan driver gives instead of its own.
fn driver_version(gpu: &str, installed: Option<&str>) -> Option<String> {
    let lower = gpu.to_ascii_lowercase();
    let vendor = if lower.contains("nvidia") {
        "NVIDIA"
    } else if lower.contains("amd") || lower.contains("radeon") {
        "AMD"
    } else if lower.contains("intel") {
        "Intel"
    } else {
        return None;
    };
    // the driver field of the GPU line (`… (Vulkan, driver <name> <info>,
    // memory …)`, aurora-render's main_thread.rs): after its first "driver ",
    // which AMD's Windows name repeats ("AMD proprietary driver 26.3.1"),
    // and before the memory field, whose "0 MB" read as Intel's version
    // when its driver gives none ("Intel Corporation Intel driver")
    let tail = gpu
        .split_once("driver ")
        .and_then(|(_, tail)| tail.split(',').next())
        .unwrap_or_default();
    // the leading digits and points of the first token that starts with a
    // digit: `26.2.5` from Mesa's `26.2.5-arch3.1`, a distribution's suffix
    let version = tail
        .split_whitespace()
        .find_map(|token| {
            let token = token.trim_start_matches(|c: char| !c.is_ascii_digit());
            let end = token.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(token.len());
            let token = token[..end].trim_end_matches('.');
            (!token.is_empty() && token.len() <= 24).then_some(token)
        })
        .or(installed)?;
    Some(format!("{vendor} driver {version}"))
}

/// Windows' version of the graphics driver, from the driver check's line
/// (`graphics driver: <driver>, installed 2024-03-12 as 31.0.101.5333: …`,
/// app/driver_check.rs, Windows only), in the start of the session log.
fn installed_driver_in(log: &str) -> Option<&str> {
    let (_, line) = log.lines().find_map(|line| line.split_once("] graphics driver: "))?;
    let (_, version) = line.split_once(", installed ")?.1.split_once(" as ")?;
    let version = version.split(':').next()?.trim();
    let digits = version.chars().all(|c| c.is_ascii_digit() || c == '.') && version.contains(|c: char| c.is_ascii_digit());
    (digits && version.len() <= 24).then_some(version)
}

/// The GPU device losses the session recovered from (`gpu-recoveries.txt`:
/// `<unix> <ms> same|safe` a line), as numbers and fixed words: how many,
/// and for the first ones when in the session, how long the recovery took
/// and whether it fell back on the safe graphics. None without any.
fn gpu_recoveries(text: &str, started_unix: u64) -> Option<String> {
    let recoveries: Vec<(u64, u64, bool)> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let unix: u64 = parts.next()?.parse().ok()?;
            let ms: u64 = parts.next()?.parse().ok()?;
            let safe = match parts.next()? {
                "safe" => true,
                "same" => false,
                _ => return None,
            };
            Some((unix.saturating_sub(started_unix), ms, safe))
        })
        .collect();
    if recoveries.is_empty() {
        return None;
    }
    let shown: Vec<String> = recoveries
        .iter()
        .take(5)
        .map(|(at, ms, safe)| format!("at {at} s ({ms} ms{})", if *safe { ", safe graphics" } else { "" }))
        .collect();
    let more = if recoveries.len() > shown.len() { ", …" } else { "" };
    Some(format!("{}: {}{more}", recoveries.len(), shown.join(", ")))
}

/// The starts of a new renderer that failed, after a GPU device loss or
/// without the VR runtime (`gpu-restart-failed.txt`: `<unix> <word>
/// again|end` a line, `RestartFailure`; `<unix> retry` when the start after
/// an `again` began), as numbers and fixed words: how many, how many of them
/// ended the recovery (the viewer closes), and for the first ones when in
/// the session, why, and how it went on: the viewer gave up, the renderer
/// was started again, or the session ended in the wait before that start.
/// A line of any other shape is left out. None without any.
fn gpu_restart_failures(text: &str, started_unix: u64) -> Option<String> {
    /// How a failed start went on.
    #[derive(Clone, Copy, PartialEq)]
    enum Next {
        GaveUp,
        /// `again`, and no `retry` line after it yet.
        Planned,
        Retried,
    }
    let mut failures: Vec<(u64, &'static str, Next)> = Vec::new();
    for line in text.lines() {
        let mut parts = line.split(' ');
        let (Some(Ok(unix)), Some(word), then, None) = (parts.next().map(str::parse::<u64>), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let next = match (word, then) {
            // the start after the last failure began
            ("retry", None) => {
                if let Some(last) = failures.last_mut().filter(|last| last.2 == Next::Planned) {
                    last.2 = Next::Retried;
                }
                continue;
            }
            (_, Some("end")) => Next::GaveUp,
            (_, Some("again")) => Next::Planned,
            _ => continue,
        };
        let Some(why) = super::RestartFailure::ALL.into_iter().find(|why| why.word() == word) else {
            continue;
        };
        failures.push((unix.saturating_sub(started_unix), why.text(), next));
    }
    if failures.is_empty() {
        return None;
    }
    let ended = failures.iter().filter(|failure| failure.2 == Next::GaveUp).count();
    let shown: Vec<String> = failures
        .iter()
        .take(5)
        .map(|(at, why, next)| {
            let next = match next {
                Next::GaveUp => "gave up",
                Next::Retried => "started again",
                Next::Planned => "the session ended before the next start",
            };
            format!("at {at} s, {why}, {next}")
        })
        .collect();
    let more = if failures.len() > shown.len() { ", …" } else { "" };
    Some(format!("{} ({ended} gave up): {}{more}", failures.len(), shown.join("; ")))
}

/// The keys of `alive.txt` published, with their labels.
const STATE_ROWS: &[(&str, &str)] = &[
    ("screen", "Screen"),
    ("fps", "Frame rate"),
    ("frame_ms", "Frame time (ms)"),
    ("window", "Window size"),
    ("preset", "Graphics preset"),
    ("ram_mb", "Memory (MB)"),
    ("private_mb", "Memory committed by the viewer (MB)"),
    ("allocator_mb", "Of it, by the viewer's own allocator (MB)"),
    (
        "memory_refused",
        "Memory requests the system refused (count / given after a wait / longest wait in ms)",
    ),
    ("meshes", "Mesh assets in memory (count / MB / MB nothing uses any more)"),
    ("pc_ram_mb", "PC memory available / total (MB)"),
    ("pc_commit_mb", "PC memory committed by all programs / limit (MB)"),
    ("vram_mb", "Video memory used / budget (MB)"),
    (
        "vram_dedicated_mb",
        "Video memory set aside for the integrated GPU, used / budget (MB)",
    ),
    (
        "vram_shared_mb",
        "Video memory the integrated GPU shares with the PC, used / budget (MB)",
    ),
    ("vram_left_out_mb", "Video memory left out of the sum, used / budget (MB)"),
    ("vram_headroom_60s_mb", "Video memory headroom, tightest in 60 s (MB)"),
    ("texture_pressure", "Texture memory pressure"),
    ("objects", "Objects"),
    ("avatars", "Avatars"),
    ("regions", "Regions"),
    ("swapchain_10s", "Swapchain recreations in 10 s (up to a GPU loss)"),
    ("image_timeouts", "Window images timed out, 1 s each (in 10 s / since the start)"),
    ("window_state", "Window state"),
    ("effects", "Effects on (graphics switches)"),
    ("options", "Graphics options (switches on, levels; fractions in hundredths)"),
    ("gpu_ms", "Last GPU frame time (ms)"),
    ("gpu_peak_ms", "Longest GPU frame in 10 s (ms, up to a GPU loss)"),
    ("gpu_peak_pass", "Heaviest pass of that frame"),
    ("gpu_peak_ao_contact", "Ambient occlusion / contact shadows of that frame (ms)"),
    ("gpu_peak_traced", "Ray-traced passes of that frame, reflections aside (ms)"),
    ("gpu_last_pass", "Heaviest pass of the last frame"),
    ("uploads", "Texture uploads since the previous note (count / MB)"),
    ("upload_peak_mb", "Largest upload of one frame (MB)"),
    ("session_s", "Seconds since the login began"),
    ("world_s", "Seconds in the world (absent while loading)"),
    ("region_s", "Seconds since the region changed"),
    ("loss_reason", "GPU loss: reason given by wgpu"),
    ("loss_cause", "GPU loss: what the message is about"),
    ("loss_seen_by", "GPU loss: first seen by"),
    ("stall_ms", "GPU held the render thread past 2 s, longest (ms)"),
    ("other_viewers", "Other Aurora viewers on this card (count / in front)"),
    ("card_used_mb", "Card memory in use by all programs (MB)"),
    ("card_others_mb", "Card memory in use by other programs (MB)"),
    ("loading", "Still loading (textures in flight / awaiting upload / geometry)"),
    (
        "web_pages",
        "Web page plugins running (count / seconds since the newest and the oldest started)",
    ),
];

/// Loader enumeration reports installed layers, not which layer was active
/// in the created instance. Publish only names of a known shape.
fn vulkan_layers(text: &str) -> Option<String> {
    let text = text.trim();
    let layer =
        |token: &str| token.len() <= 48 && token.starts_with("VK_LAYER_") && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    (text.len() <= 900 && text.split(',').all(layer)).then(|| text.to_owned())
}

/// The VR runtime of the session, from aurora-render xr_device.rs's lines,
/// which give a fixed name only (the runtime's own name stays in the log).
fn xr_runtime_in(head: &str, tail: &str) -> Option<String> {
    const KNOWN: [&str; 5] = ["SteamVR", "Meta", "Virtual Desktop", "Monado", "Windows Mixed Reality"];
    let runtime = [head, tail]
        .into_iter()
        .flat_map(str::lines)
        .filter_map(|line| line.split_once(" OpenXR runtime loaded: ").map(|(_, name)| name))
        .find(|name| KNOWN.contains(name) || *name == "other OpenXR runtime")?;
    let created = [head, tail]
        .into_iter()
        .flat_map(str::lines)
        .any(|line| line.ends_with(" OpenXR runtime created Vulkan device"));
    Some(format!(
        "{runtime}, {}",
        if created {
            "which created the Vulkan device"
        } else {
            "no Vulkan device of its own noted"
        }
    ))
}

/// The GPU errors wgpu handed to the viewer, first of each in the order they
/// came, with how many there were: `out-of-memory`, with the call when the
/// log names it (`out-of-memory in Device::create_bind_group`, #2497), or
/// the wgpu operation that failed, never the rest of the message, whose
/// labels are free text. A session stuck on these errors (#2311, x155)
/// otherwise says nothing of what failed. The first ones come first: they
/// are usually the cause. A line of any other module or level is left out,
/// as in [`gpu_work_in`].
fn gpu_errors_in(head: &str, tail: &str) -> Option<String> {
    const SHOWN: usize = 10;
    let mut found: Vec<(String, usize)> = Vec::new();
    for text in [head_only(head, tail), tail] {
        for error in wgpu_errors(text) {
            let name = wgpu_error_name(&error);
            match found.iter_mut().find(|(seen, _)| *seen == name) {
                Some((_, count)) => *count = count.saturating_add(error.count),
                None => found.push((name, error.count)),
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    let more = if found.len() > SHOWN { ", …" } else { "" };
    found.truncate(SHOWN);
    let names: Vec<_> = found.iter().map(|(name, count)| format!("{name} (x{count})")).collect();
    Some(format!("{}{more}", names.join(", ")))
}

/// One wgpu error of the log (`wgpu error: …`, aurora-render
/// main_thread.rs and gpu_alloc.rs): its time, its message (the rest of its header line and
/// the lines below it, the repeat count taken off) and how many errors it
/// stands for.
struct WgpuError<'a> {
    time: &'a str,
    lines: Vec<&'a str>,
    count: usize,
}

fn wgpu_errors(text: &str) -> Vec<WgpuError<'_>> {
    let mut errors: Vec<WgpuError<'_>> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if log_header(line) {
            open = false;
            let Some((record, message)) = line.split_once("] wgpu error: ") else {
                continue;
            };
            // the device's handler, or an error scope of gpu_alloc.rs (the
            // render targets refused while video memory is full, #2887)
            if !record.ends_with(" ERROR aurora_render::main_thread") && !record.ends_with(" ERROR aurora_render::gpu_alloc") {
                continue;
            }
            let time = record.trim_start_matches('[').split_whitespace().next().unwrap_or("unknown");
            errors.push(WgpuError {
                time,
                lines: vec![message],
                count: 1,
            });
            open = true;
        } else if open && let Some(error) = errors.last_mut() {
            error.lines.push(line);
        }
    }
    let trim = |lines: &mut Vec<&str>| {
        while lines.len() > 1 && lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
    };
    for error in &mut errors {
        trim(&mut error.lines);
        if let Some(last) = error.lines.last_mut()
            && let Some((count, rest)) = repeated_count(last)
        {
            error.count = count.max(1);
            *last = rest;
        }
        trim(&mut error.lines);
    }
    errors
}

/// The count `LogThrottle::note` (aurora-render gpu_alloc.rs) puts at the
/// end of a record that stands for several errors, ` (repeated N times in
/// the last S s)`, and the line without it. N counts every call since the
/// last line written, this one included. The count ends the record's last
/// line: on a line of its own after a message that ends with a newline
/// (wgpu's validation errors), after the text otherwise (out-of-memory,
/// #2497).
fn repeated_count(line: &str) -> Option<(usize, &str)> {
    let (before, rest) = line.rsplit_once("(repeated ")?;
    let (count, after) = rest.split_once(" times in the last ")?;
    let seconds = after.strip_suffix(" s)")?;
    if seconds.is_empty() || !seconds.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((count.parse().ok()?, before.trim_end()))
}

/// What the report calls an error: `out-of-memory`, with the call when the
/// message names one, else the operation that failed, else `other`.
fn wgpu_error_name(error: &WgpuError<'_>) -> String {
    let out_of_memory = error.lines.first().is_some_and(|line| line.starts_with("Out of Memory"));
    let operation = error_operation(&error.lines[1..]);
    match (out_of_memory, operation) {
        (true, Some(operation)) => format!("out-of-memory in {operation}"),
        (true, None) => "out-of-memory".to_owned(),
        (false, Some(operation)) => operation,
        (false, None) => "other".to_owned(),
    }
}

/// The operation an error's message names, from its first `In …` line.
/// `CommandEncoder::finish` and `Queue::submit` also name the kind of object
/// they could not use when the message says so (`Queue::submit: invalid
/// Texture`): a command buffer that recorded an invalid object is refused at
/// both (#5550, #5659), and only the object's kind tells which part of the
/// viewer recorded it. The other operations are refused for the object they
/// were given, which their name already says. The label stays out, as free
/// text.
fn error_operation(lines: &[&str]) -> Option<String> {
    let operation = lines
        .iter()
        .find_map(|line| line.trim_start().strip_prefix("In "))
        .and_then(gpu_operation)?;
    let object = ["CommandEncoder::finish", "Queue::submit"]
        .contains(&operation)
        .then(|| lines.iter().find_map(|line| unusable_object(line)))
        .flatten();
    Some(match object {
        Some(object) => format!("{operation}: {object}"),
        None => operation.to_owned(),
    })
}

/// `invalid Texture` from wgpu's `Texture with '…' label is invalid`, and
/// `destroyed Buffer` from `Buffer with '…' label has been destroyed`
/// (wgpu-core resource.rs, `InvalidResourceError`, `DestroyedResourceError`,
/// `ResourceErrorIdent`): the kind of object, one of wgpu's own type names,
/// never its label.
fn unusable_object(line: &str) -> Option<String> {
    // wgpu-core's `ResourceType::TYPE` names: those of `impl_resource_type!`,
    // and `Surface` (instance.rs)
    const KINDS: [&str; 26] = [
        "Adapter",
        "BindGroup",
        "BindGroupLayout",
        "Blas",
        "Buffer",
        "CommandBuffer",
        "CommandEncoder",
        "ComputePass",
        "ComputePipeline",
        "Device",
        "ExternalTexture",
        "PipelineCache",
        "PipelineLayout",
        "QuerySet",
        "Queue",
        "RenderBundle",
        "RenderBundleEncoder",
        "RenderPass",
        "RenderPipeline",
        "Sampler",
        "ShaderModule",
        "StagingBuffer",
        "Surface",
        "Texture",
        "TextureView",
        "Tlas",
    ];
    let (kind, rest) = line.trim().split_once(" with '")?;
    let state = if rest.ends_with("' label is invalid") {
        "invalid"
    } else if rest.ends_with("' label has been destroyed") {
        "destroyed"
    } else {
        return None;
    };
    KINDS.contains(&kind).then(|| format!("{state} {kind}"))
}

/// The part of the log's head its tail does not hold too. A log shorter
/// than the head and the tail together is in both where they overlap, and
/// an error read twice would be counted twice: the head stops where the
/// tail's first whole record begins.
fn head_only<'a>(head: &'a str, tail: &str) -> &'a str {
    let Some(first) = tail.lines().find(|line| log_header(line)) else {
        return head;
    };
    let mut at = 0;
    for line in head.split_inclusive('\n') {
        if line.trim_end_matches(['\n', '\r']) == first {
            return &head[..at];
        }
        at += line.len();
    }
    head
}

/// The most recent distinct wgpu error blocks from the retained private log.
/// The raw text contains resource labels, so this artifact never enters the
/// public report. Its fixed cap keeps it below 1 MiB.
fn gpu_error_ring(log: &str, loss_unix: Option<u64>) -> Vec<String> {
    const MAX_ERRORS: usize = 50;
    const MAX_ENTRY_BYTES: usize = 16 * 1024;
    // (time of the newest, message, count), the newest last
    let mut blocks: Vec<(&str, String, usize)> = Vec::new();
    for error in wgpu_errors(log) {
        let mut body = error.lines.join("\n");
        body.truncate(body.floor_char_boundary(MAX_ENTRY_BYTES));
        if let Some(index) = blocks.iter().position(|(_, prior, _)| *prior == body) {
            let (_, prior, count) = blocks.remove(index);
            blocks.push((error.time, prior, count.saturating_add(error.count)));
            continue;
        }
        if blocks.len() == MAX_ERRORS {
            blocks.remove(0);
        }
        blocks.push((error.time, body, error.count));
    }
    let end = loss_unix.and_then(|s| chrono::DateTime::from_timestamp(s as i64, 0));
    blocks
        .into_iter()
        .map(|(at, body, count)| {
            let age = match (chrono::DateTime::parse_from_rfc3339(at), end) {
                (Ok(at), Some(end)) => format!("{}s before session end", end.signed_duration_since(at).num_seconds().max(0)),
                _ => "age unavailable".into(),
            };
            let lines: Vec<_> = body.lines().collect();
            let operation = error_operation(&lines).unwrap_or_else(|| "other".to_owned());
            format!("time={at} operation={operation} count={count} age={age}\n{body}")
        })
        .collect()
}

fn log_header(line: &str) -> bool {
    let Some(header) = line
        .strip_prefix('[')
        .and_then(|line| line.split_once("] ").map(|(header, _)| header))
    else {
        return false;
    };
    let mut fields = header.split_whitespace();
    let Some(timestamp) = fields.next() else { return false };
    if chrono::DateTime::parse_from_rfc3339(timestamp).is_err() {
        return false;
    }
    let Some(level) = fields.next() else { return false };
    if !["TRACE", "DEBUG", "INFO", "WARN", "ERROR"].contains(&level) {
        return false;
    }
    let Some(target) = fields.next() else { return false };
    target.len() <= 96
        && target
            .split("::")
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
}

/// `Queue::write_buffer` from wgpu's `Queue::write_buffer, label = '…'`
/// (wgpu-core error.rs, `ContextError`): an object wgpu names and a method's
/// name, nothing else. wgpu calls `CommandEncoder::finish` `a
/// CommandEncoder` (wgpu backend wgpu_core.rs, `command_encoder_finish`).
fn gpu_operation(text: &str) -> Option<&str> {
    const OBJECTS: [&str; 13] = [
        "Blas",
        "Buffer",
        "CommandEncoder",
        "ComputePass",
        "ComputePipeline",
        "Device",
        "Instance",
        "Queue",
        "RenderBundleEncoder",
        "RenderPass",
        "RenderPipeline",
        "Surface",
        "Texture",
    ];
    let operation = text.split(',').next()?.trim_end();
    if operation == "a CommandEncoder" {
        return Some("CommandEncoder::finish");
    }
    let (object, method) = operation.split_once("::")?;
    (operation.len() <= 64
        && OBJECTS.contains(&object)
        && !method.is_empty()
        && method.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    .then_some(operation)
}

/// A state value as the watchdog writes it: a number (a `-` before it for
/// a headroom gone negative), numbers joined by `/` or `x`, a list of the
/// effect words or of the option words, or one of the fixed names; anything
/// else is not published.
pub(crate) fn state_value(value: &str) -> Option<String> {
    use super::watchdog::{EFFECT_WORDS, OPTION_WORDS, WINDOW_STATES};
    let names = [
        "yes",
        "no",
        "unknown",
        "other",
        "none",
        "device-lost",
        "out-of-memory",
        "timeout",
        "callback",
        "wait",
        "start",
        "demo",
    ];
    let screens = ["login", "loading", "world", "potato", "low", "medium", "high", "deluxe", "custom"];
    // the passes of `GpuElement::key`
    let passes = [
        "shadows_depth",
        "effects",
        "terrain_sky",
        "objects",
        "water",
        "transparent",
        "weather",
        "post",
    ];
    let numeric = |v: &str| {
        let digits = v.strip_prefix('-').unwrap_or(v);
        !digits.is_empty() && v.len() <= 12 && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    };
    let effect = |token: &str| {
        let word = token.trim_end_matches(|c: char| c.is_ascii_digit());
        EFFECT_WORDS.contains(&word) && token.len() <= 24
    };
    let option = |token: &str| {
        let word = token.trim_end_matches(|c: char| c.is_ascii_digit());
        OPTION_WORDS.contains(&word) && token.len() <= 32
    };
    let ok = names.contains(&value)
        || screens.contains(&value)
        || passes.contains(&value)
        || WINDOW_STATES.contains(&value)
        || numeric(value)
        || (value.contains(['/', 'x']) && value.split(['/', 'x']).count() <= 3 && value.split(['/', 'x']).all(numeric))
        || (value.len() <= 400 && value.split(',').all(effect))
        || (value.len() <= 2000 && value.split(',').all(option));
    ok.then(|| value.to_owned())
}

/// What a missing watcher's word means. Only Windows gives a boot time
/// (crash/native.rs). Off Windows no watcher outlives the viewer: the words
/// the crash triage keys on stay ("stopped together"), the system is not
/// named.
fn unseen_end(tick: Option<u64>, boot_unix: Option<u64>, windows: bool) -> &'static str {
    match (tick, boot_unix) {
        (Some(tick), Some(boot)) if boot > tick && boot - tick <= RESTART_WINDOW => {
            "not seen: Windows started again right after (system crash, power loss or forced restart)"
        }
        _ if windows => "not seen: the viewer and its watcher stopped together (process tree ended, or Windows stopped)",
        _ => "not seen: the viewer and its watcher stopped together (process ended from outside, or the system stopped)",
    }
}

/// The end the kernel's out-of-memory kill line (crash/os_events.rs) tells:
/// a fixed text, the line itself stays private.
fn oom_kill_end(line: &str) -> Option<&'static str> {
    let line = line.trim();
    if line.is_empty() {
        None
    } else if line.contains("Memory cgroup out of memory") {
        Some("seen in the kernel log: the out-of-memory killer ended the viewer at its memory limit (control group)")
    } else {
        Some("seen in the kernel log: the out-of-memory killer ended the viewer")
    }
}

/// The exit code of an abort: the standard library's, after a failed
/// allocation among others.
const FAST_FAIL: u32 = 0xC000_0409;

/// How long a refused allocation waited (ms), and the refusals of the
/// session by then (allocator/refused.rs `Counts`).
type Waited = (u32, String);

/// The last failed allocation of `oom.txt` (crash/native.rs): its size, its
/// wait (None: a viewer from before there was one) and its stack,
/// re-validated like the others.
fn out_of_memory(text: &str) -> Option<(u64, Option<Waited>, Stack)> {
    let last = text.rsplit("Out of memory: ").next().filter(|_| text.contains("Out of memory: "))?;
    let (first, rest) = last.split_once('\n')?;
    let size = first.strip_suffix(" bytes")?.parse().ok()?;
    let waited = rest.lines().next().and_then(|line| {
        let (ms, counts) = line.strip_prefix("Waited: ")?.split_once(" ms, refused ")?;
        Some((ms.parse().ok()?, state_value(counts)?))
    });
    Some((size, waited, Stack::parse(rest)))
}

/// `Native signal 11 (SIGSEGV)`, the first line of a Linux `native.txt`
/// (crash/linux.rs): the number and a name of the fixed list only.
fn native_signal(line: &str) -> Option<(u8, &'static str)> {
    let (number, name) = line.strip_prefix("Native signal ")?.split_once(' ')?;
    let name = ["SIGSEGV", "SIGBUS", "SIGILL", "SIGFPE", "SIGABRT"]
        .into_iter()
        .find(|known| name.strip_prefix('(').and_then(|n| n.strip_suffix(')')) == Some(*known))?;
    Some((number.parse().ok()?, name))
}

/// The usual meaning of an exit code, for the reader of the report.
fn exit_code_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0x0000_0001 => "ended from outside, as by Task Manager, or exit(1)",
        0x4001_0004 => "ended by a debugger or the end of the Windows session",
        0xC000_0005 => "access violation",
        0xC000_001D => "illegal instruction",
        0xC000_00FD => "stack overflow",
        0xC000_0374 => "heap corruption",
        0xC000_0409 => "fast fail: abort, out of memory or a security check",
        0xC000_013A => "ended by Ctrl+C",
        // STATUS_APPLICATION_HANG: Windows judged the window hung and ended
        // the process, as when "Close the program" is chosen on a window
        // marked "Not responding".
        0xCFFF_FFFF => "ended by Windows as not responding",
        _ => return None,
    })
}

/// The stacks of `freeze.txt`, one per `Thread: <name>` block.
fn threads(text: &str) -> Vec<(&'static str, Stack)> {
    let mut out = Vec::new();
    for block in text.split("Thread: ").skip(1) {
        let (name, rest) = block.split_once('\n').unwrap_or((block, ""));
        // Only the names the watchdog asks for are published.
        let name = match name.trim() {
            "main" => "main",
            "aurora-render" => "aurora-render",
            _ => continue,
        };
        let stack = Stack::parse(rest);
        if !stack.frames.is_empty() {
            out.push((name, stack));
        }
    }
    out
}

/// Frames written by `native::write_modules`, re-validated: the session
/// folder is local data, and the result is published.
struct Stack {
    fault: Option<String>,
    frames: Vec<String>,
    modules: Vec<String>,
    walk: Walk,
}

/// How the walk of a stack ended, as its file says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Walk {
    /// No `Stack walk:` line: written by a build that did not write them.
    Unknown,
    /// Begun, with no end after it: the crash handler stopped while
    /// writing the stack, which holds only the frames written before.
    CutShort,
    Ended(WalkEnd),
}

/// The `Stack walk` row a stack file's `text` publishes, for the writers'
/// tests: what they write is what this reads.
#[cfg(test)]
pub(super) fn published_walk(text: &str) -> Option<&'static str> {
    walk_row(Stack::parse(text).walk)
}

/// The `Stack walk` row of the report: fixed text only, the triage reads
/// its first words (`scripts/tools/crash-triage.ps1`, `Read-CrashReport`).
fn walk_row(walk: Walk) -> Option<&'static str> {
    Some(match walk {
        Walk::Unknown => return None,
        Walk::CutShort => "cut short: the crash handler stopped while writing it",
        Walk::Ended(WalkEnd::Finished) => "finished",
        Walk::Ended(WalkEnd::Limit) => "stopped early: at the frame limit",
        Walk::Ended(WalkEnd::FrameCheck) => "stopped early: a frame base outside the stack",
        Walk::Ended(WalkEnd::Stuck) => "stopped early: the stack did not move",
        Walk::Ended(WalkEnd::LeftStack) => "stopped early: a frame outside the stack",
        Walk::Ended(WalkEnd::NoModule) => "stopped early: a frame in no module",
        Walk::Ended(WalkEnd::NoCaller) => "stopped early: no return address on the stack",
        Walk::Ended(WalkEnd::NotUnwound) => "stopped early: not unwound past the caller",
    })
}

impl Stack {
    fn parse(text: &str) -> Stack {
        let mut stack = Stack {
            fault: None,
            frames: Vec::new(),
            modules: Vec::new(),
            walk: Walk::Unknown,
        };
        #[derive(PartialEq)]
        enum Section {
            Other,
            Frames,
            Modules,
        }
        let mut section = Section::Other;
        let mut reached_stack = false;
        for line in text.lines() {
            // `panic.txt` is appended to: a later panic's header, frames
            // and walk are its own, also when the first record has no end
            // line (its walk then stays cut short). A header counts only
            // once this record's stack began: before it, the line is the
            // panic's own message, which is written as it stands.
            if reached_stack && line.starts_with("Rust panic: ") {
                break;
            }
            reached_stack |= line == WALK_STARTED || line == "Native stack (modules):";
            if line == WALK_STARTED {
                if stack.walk != Walk::Unknown {
                    break;
                }
                (stack.walk, section) = (Walk::CutShort, Section::Other);
                continue;
            }
            // The first end line ends the stack.
            if let Some(end) = WalkEnd::from_line(line) {
                stack.walk = Walk::Ended(end);
                break;
            }
            match line {
                "Native stack (modules):" => section = Section::Frames,
                "Modules:" => section = Section::Modules,
                _ if line.starts_with("Fault: ") => stack.fault = frame(&line["Fault: ".len()..]),
                _ if section == Section::Frames => match line.split_once(": ") {
                    Some((index, "?")) if index.bytes().all(|b| b.is_ascii_digit()) => stack.frames.push("?".into()),
                    Some((index, location)) if index.bytes().all(|b| b.is_ascii_digit()) => match frame(location) {
                        Some(frame) => stack.frames.push(frame),
                        None => section = Section::Other,
                    },
                    _ => section = Section::Other,
                },
                _ if section == Section::Modules => match module(line) {
                    Some(module) => stack.modules.push(module),
                    None => section = Section::Other,
                },
                _ => {}
            }
        }
        stack
    }

    /// The frames above the fault are the exception filter's own.
    fn trimmed(&self) -> &[String] {
        let start = self
            .fault
            .as_ref()
            .and_then(|fault| self.frames.iter().position(|frame| frame == fault))
            .unwrap_or(0);
        let frames = &self.frames[start..];
        &frames[..frames.len().min(MAX_FRAMES)]
    }
}

fn name(value: &str) -> Option<&str> {
    (!value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
        .then_some(value)
}

fn hex(value: &str, max: usize) -> Option<&str> {
    (!value.is_empty() && value.len() <= max && value.bytes().all(|b| b.is_ascii_hexdigit())).then_some(value)
}

fn hex32(value: &str) -> Option<u32> {
    u32::from_str_radix(hex(value, 8)?, 16).ok()
}

fn frame(value: &str) -> Option<String> {
    let (module, offset) = value.split_once("+0x")?;
    Some(format!("{}+0x{}", name(module)?, hex(offset, 16)?))
}

fn module(line: &str) -> Option<String> {
    let mut parts = line.split(' ');
    let mut result = name(parts.next()?)?.to_owned();
    for part in parts {
        let (key, value) = part.split_once('=')?;
        if !matches!(key, "id" | "code") {
            return None;
        }
        // A GNU build ID can be 32 bytes (crash/linux.rs).
        result.push_str(&format!(" {key}={}", hex(value, 64)?));
    }
    Some(result)
}

/// `panicked at <file>:<line>:<column>:` reduced to a path inside the
/// sources: a local build's absolute paths name the developer's folders.
fn panic_location(line: &str) -> Option<String> {
    let location = line.strip_prefix("Rust panic: panicked at ")?.strip_suffix(':')?;
    let mut parts = location.rsplitn(3, ':');
    let (column, row, file) = (parts.next()?, parts.next()?, parts.next()?);
    if !column.bytes().chain(row.bytes()).all(|b| b.is_ascii_digit()) || column.is_empty() || row.is_empty() {
        return None;
    }
    let file = file.replace('\\', "/");
    let file = if let Some((_, rest)) = file.split_once("/registry/src/") {
        // Crate sources: drop the registry index folder.
        rest.split_once('/')?.1
    } else if let Some(index) = file.find("/library/").filter(|_| file.contains("/rustc/")) {
        &file[index + 1..]
    } else if let Some(index) = file.find("crates/") {
        &file[index..]
    } else if file.starts_with('/') || file.as_bytes().get(1) == Some(&b':') {
        file.rsplit('/').next()?
    } else {
        &file
    };
    file.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/'))
        .then(|| format!("{file}:{row}:{column}"))
}

/// A line of a panic's message that `Stack::parse` would read as part of
/// the stack: a walk line, a later panic's header, a fault or a section
/// heading. The panic hook writes such a line indented (`quoted_message`),
/// so a message never ends, starts or replaces the stack written after it.
fn reserved_line(line: &str) -> bool {
    ["Stack walk: ", "Rust panic: ", "Fault: "]
        .iter()
        .any(|prefix| line.starts_with(prefix))
        || matches!(line, "Native stack (modules):" | "Modules:")
}

/// A panic's message as the hook writes it to `panic.txt`: each line
/// `Stack::parse` reads (`reserved_line`) is indented by two spaces, the
/// others stay as they are.
pub(super) fn quoted_message(message: &str) -> String {
    let mut out = String::with_capacity(message.len() + 8);
    for (index, line) in message.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if reserved_line(line.strip_suffix('\r').unwrap_or(line)) {
            out.push_str("  ");
        }
        out.push_str(line);
    }
    out
}

/// The operating system's error number named by the message of the first
/// panic of `panic.txt`: `Os { code: 10022, kind: … }` when the panic
/// printed a `std::io::Error` with `{:?}` (tokio's "unexpected error when
/// polling the I/O driver", an `unwrap` or `expect` on an I/O result), or
/// `(os error 10022)` with `{}`. Only the number is read: the message's
/// text stays on the PC. A message that names several gives its last. The
/// message ends where the panic's stack, or a later panic, begins.
fn panic_os_error(panic: &str) -> Option<i32> {
    panic
        .lines()
        .skip(1)
        .take_while(|line| {
            let frame = line
                .trim_start()
                .split_once(": ")
                .is_some_and(|(index, _)| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()));
            !frame && !line.starts_with("Rust panic: ") && *line != "Native stack (modules):" && *line != WALK_STARTED
        })
        .filter_map(os_error_code)
        .last()
}

fn os_error_code(line: &str) -> Option<i32> {
    // The last one on the line: the error ends a message, and the text
    // before it (a file name the message quotes) may hold the same words.
    let (at, start, end) = [("Os { code: ", ", kind: "), ("(os error ", ")")]
        .into_iter()
        .filter_map(|(start, end)| Some((line.rfind(start)?, start, end)))
        .max_by_key(|&(at, ..)| at)?;
    let rest = &line[at + start.len()..];
    let number = &rest[..rest.find(end)?];
    let digits = number.strip_prefix('-').unwrap_or(number);
    // An i32, as the standard library holds it: Windows prints an HRESULT
    // as a negative number.
    (!digits.is_empty() && digits.len() <= 10 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| number.parse().ok())
        .flatten()
}

/// The number and what this system's standard library calls it (the report
/// is written on the PC that crashed), e.g. `10022 (InvalidInput)`. The
/// kind is computed here, never taken from the message.
fn os_error_text(code: i32) -> String {
    let kind = format!("{:?}", std::io::Error::from_raw_os_error(code).kind());
    if kind.bytes().all(|b| b.is_ascii_alphanumeric()) && !kind.is_empty() {
        format!("{code} ({kind})")
    } else {
        code.to_string()
    }
}

/// Fixed identifiers of our own build (version, commit, profile).
fn token(value: &str, max: usize) -> String {
    let value: String = value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'))
        .take(max)
        .collect();
    if value.is_empty() { "unknown".into() } else { value }
}

/// System and driver labels: no markup, no table separator.
pub(super) fn label(value: &str, max: usize) -> String {
    let value: String = value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '(' | ')' | ',' | '+' | '/'))
        .take(max)
        .collect();
    value.trim().to_owned()
}

/// The CPU row: `label`'s characters, with the "@" of a brand such as
/// "CPU @ 3.60GHz" turned into a space first (`label` drops it, which would
/// glue "KX-U6780A@2.7GHz" together), and every run of spaces made one.
fn cpu_label(cpu: &str) -> String {
    label(&cpu.replace('@', " "), 120).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The overlay hooks that came into the process (`overlay-hooks.txt`, one
/// file name per line), each checked again against the fixed list of
/// overlay_hooks.rs: only its names are published.
fn overlay_hooks(text: &str) -> Option<String> {
    let mut hooks: Vec<&crate::overlay_hooks::Hook> = Vec::new();
    for hook in text.lines().filter_map(|line| crate::overlay_hooks::known(line.trim())) {
        if !hooks.contains(&hook) {
            hooks.push(hook);
        }
    }
    (!hooks.is_empty()).then(|| {
        hooks
            .iter()
            .map(|hook| format!("{}, {}", hook.program, hook.file))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

/// What follows `marker` on the first line of the log that has it.
fn logged<'a>(log: &'a str, marker: &str) -> Option<&'a str> {
    log.lines().find_map(|line| line.split_once(marker)).map(|(_, value)| value)
}

/// The card of the session and its driver: the line that names the card
/// opened. The warnings about the cards share its start, and come first, so
/// they are left out: "GPU: no discrete GPU visible…" stood for the card in
/// every report from an integrated GPU. A crash while the device opens comes
/// before that line: then the card that would have been chosen, in the order
/// of adapter_choice.rs, from the list of adapters.
fn gpu_in(log: &str) -> Option<&str> {
    if let Some(gpu) = log.lines().find_map(opened_card) {
        return Some(gpu);
    }
    let adapters: Vec<&str> = log
        .lines()
        .filter_map(|line| line.split_once("] GPU adapter "))
        .filter_map(|(_, adapter)| adapter.split_once(": "))
        .map(|(_, adapter)| adapter)
        .collect();
    let can_present = |adapter: &&&str| adapter.contains(", can present");
    adapters
        .iter()
        .filter(can_present)
        .find(|adapter| adapter.contains("(discrete, "))
        .or_else(|| adapters.iter().find(can_present))
        .or(adapters.first())
        .copied()
}

/// The card a line of the log says was opened.
fn opened_card(line: &str) -> Option<&str> {
    let (_, card) = line.split_once("] GPU: ").filter(|_| !line.contains(" WARN "))?;
    Some(card)
}

/// Whether the session of this log opened more than one card: a recovery can
/// open another than the one lost. The whole log is read, a line at a time,
/// and only the renderer's own lines count: a line of any other module can
/// quote anything. The memory is left out, which the same card may give anew
/// each time.
fn several_cards(log: &Path) -> bool {
    use std::io::BufRead;
    let Ok(file) = std::fs::File::open(log) else {
        return false;
    };
    let mut first: Option<String> = None;
    std::io::BufReader::new(file).split(b'\n').map_while(Result::ok).any(|line| {
        let line = String::from_utf8_lossy(&line);
        let own = line
            .split_once("] ")
            .is_some_and(|(head, _)| head.ends_with(" INFO  aurora_render::main_thread"));
        opened_card(&line).filter(|_| own).is_some_and(|card| {
            let card = card.split(", memory ").next().unwrap_or(card);
            first.get_or_insert_with(|| card.to_owned()) != card
        })
    })
}

/// The viewer and the card of the session `dir`, as the Version and GPU
/// rows of a report of its own would name them, but for a session that
/// opened several cards: which of them was lost is not known here.
pub(super) fn viewer_and_card(dir: &Path) -> Option<String> {
    let version = token(&super::load(dir).ok()?.version, 40);
    let path = dir.join("session.log");
    if several_cards(&path) {
        return Some(format!("Aurora {version}, more than one card or driver"));
    }
    let (head, _) = log(&path);
    let card = gpu_in(&head).map(|gpu| format!(", {}", label(gpu, 160))).unwrap_or_default();
    Some(format!("Aurora {version}{card}"))
}

/// The warning about the cards, when there is one (adapter_choice.rs). A
/// software renderer drawing comes after the other warnings and says more
/// (#3740): it is taken first. Only the warnings of the first device opened,
/// the one the GPU row names: they all come before its line, and a recovery
/// that opens another later writes its own.
fn gpu_notice_in(log: &str) -> Option<&str> {
    let notices = || {
        log.lines()
            .take_while(|line| line.contains(" WARN ") || !line.contains("] GPU: "))
            .filter(|line| line.contains(" WARN "))
            .filter_map(|line| line.split_once("] GPU: "))
            .map(|(_, notice)| notice)
    };
    notices()
        .find(|notice| notice.starts_with(aurora_render::adapter_choice::SOFTWARE_LOG))
        .or_else(|| notices().next())
}

fn device_lost_in(tail: &str) -> bool {
    tail.lines().any(|line| line.contains("] GPU device lost ("))
}

/// Later losses published at most (the recovery closes at the third).
const MAX_LATER_LOSSES: usize = 4;

/// The "GPU work at the loss" row and the "GPU work at the later losses"
/// one, from the lines the device-lost callback logged
/// (`[… ERROR aurora_render::main_thread] GPU work at the loss: …`),
/// rebuilt by [`gpu_work_row`]. A line of any other module or level is
/// left out: a name logged elsewhere could carry the marker.
///
/// The first row is the loss that began the end of the session: the
/// oldest of the last losses less than [`LOSS_CHAIN_S`] apart. Each
/// recovery makes a new device, whose own line follows; the newest line
/// alone described the last of them, often a recovery's device lost before
/// its first frame ("nothing submitted yet"), and hid the loss that
/// mattered (RX 9070 XT reports of 0.9.3, #2238). A line without a
/// readable time stays with the line after it.
fn gpu_work_in(tail: &str) -> Option<(String, Option<String>)> {
    let lines: Vec<(Option<i64>, String)> = tail
        .lines()
        .filter_map(|line| {
            let (head, text) = line.split_once("] GPU work at the loss: ")?;
            if !head.ends_with(" ERROR aurora_render::main_thread") {
                return None;
            }
            let at = head
                .strip_prefix('[')
                .and_then(|head| head.split_whitespace().next())
                .and_then(|stamp| chrono::DateTime::parse_from_rfc3339(stamp).ok())
                .map(|at| at.timestamp());
            Some((at, gpu_work_row(text)?))
        })
        .collect();
    let mut start = lines.len().checked_sub(1)?;
    while start > 0 {
        let apart = match (lines[start - 1].0, lines[start].0) {
            (Some(before), Some(after)) => after - before,
            _ => 0,
        };
        if apart > LOSS_CHAIN_S {
            break;
        }
        start -= 1;
    }
    let chain = &lines[start..];
    let later: Vec<String> = chain
        .iter()
        .enumerate()
        .skip(1)
        .take(MAX_LATER_LOSSES)
        .map(|(i, (_, row))| format!("loss {}: {row}", i + 1))
        .collect();
    Some((chain[0].1.clone(), (!later.is_empty()).then(|| later.join(" / "))))
}

/// The row rebuilt from the line's frame numbers, ages (`d.ddd`) and one
/// of the fixed endings of aurora-render's `hang_or_fault`; a line that
/// does not parse whole gives nothing, so that no text of the log is
/// published as it is.
fn gpu_work_row(text: &str) -> Option<String> {
    let text = text.trim();
    if text == aurora_render::GPU_WORK_NONE {
        return Some(text.to_owned());
    }
    let rest = text.strip_prefix("last submission frame ")?;
    let (frame, rest) = rest.split_once(", ")?;
    let frame: u64 = frame.parse().ok()?;
    let (age, rest) = rest.split_once(" s before, ")?;
    let age = seconds(age)?;
    let (state, rest) = ["not finished", "finished"]
        .iter()
        .find_map(|state| rest.strip_prefix(&format!("{state}, ")).map(|rest| (*state, rest)))?;
    let (last, verdict) = match rest.strip_prefix("none finished yet, ") {
        Some(verdict) => ("none finished yet".to_owned(), verdict),
        None => {
            let rest = rest.strip_prefix("frame ")?;
            let (finished, rest) = rest.split_once(" finished ")?;
            let finished: u64 = finished.parse().ok()?;
            let (finished_age, verdict) = rest.split_once(" s before, ")?;
            (format!("frame {finished} finished {} s before", seconds(finished_age)?), verdict)
        }
    };
    let verdict = aurora_render::GPU_WORK_VERDICTS.iter().find(|v| **v == verdict)?;
    // a watchdog's latency, unmeasured; not after the stalled GPU's hang,
    // which the viewer saw itself: its ending says the card finished
    // nothing for 0.5 s or more before the loss
    let stalled = *verdict == aurora_render::GPU_WORK_VERDICTS[4];
    let detection_note = if (verdict.starts_with("a hang") && !stalled) || verdict.starts_with("undecided") {
        "; noticed after about 1 s (detection latency; actual hang duration unknown)"
    } else {
        ""
    };
    Some(format!(
        "last submission frame {frame}, {age} s before, {state}, {last}, {verdict}{detection_note}"
    ))
}

/// The "Open files at the loss" row, from the line open_files.rs logged
/// at the loss that began the end of the session (the
/// oldest of the last lines less than [`LOSS_CHAIN_S`] apart, as
/// [`gpu_work_in`]); rebuilt by [`open_files_row`].
fn open_files_in(tail: &str) -> Option<String> {
    let lines: Vec<(Option<i64>, String)> = tail
        .lines()
        .filter_map(|line| {
            let (head, text) = line.split_once(&format!("] {}", super::open_files::LINE_PREFIX))?;
            if !head.ends_with(" ERROR aurora_viewer::crash::open_files") {
                return None;
            }
            let at = head
                .strip_prefix('[')
                .and_then(|head| head.split_whitespace().next())
                .and_then(|stamp| chrono::DateTime::parse_from_rfc3339(stamp).ok())
                .map(|at| at.timestamp());
            Some((at, open_files_row(text)?))
        })
        .collect();
    let mut start = lines.len().checked_sub(1)?;
    while start > 0 {
        let apart = match (lines[start - 1].0, lines[start].0) {
            (Some(before), Some(after)) => after - before,
            _ => 0,
        };
        if apart > LOSS_CHAIN_S {
            break;
        }
        start -= 1;
    }
    Some(lines[start].1.clone())
}

/// `<count> of <limit> (<kind> <n>, …)`, rebuilt from its numbers and the
/// kinds open_files.rs names (`OPEN_FILE_KINDS`); a line that does not
/// parse whole gives nothing.
fn open_files_row(text: &str) -> Option<String> {
    let number = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    let (total, rest) = text.trim().split_once(" of ")?;
    let total = number(total)?;
    let (limit, rest) = rest.split_once(" (")?;
    let limit = match limit {
        "unknown" => "unknown".to_owned(),
        l => number(l)?.to_string(),
    };
    let kinds = rest.strip_suffix(')')?;
    let mut parts = Vec::new();
    if !kinds.is_empty() {
        for part in kinds.split(", ") {
            let (kind, n) = part.rsplit_once(' ')?;
            let kind = super::open_files::OPEN_FILE_KINDS.iter().find(|k| **k == kind)?;
            parts.push(format!("{kind} {}", number(n)?));
        }
    }
    Some(format!("{total} of {limit} ({})", parts.join(", ")))
}

/// An age as the line writes it: digits, a point, three digits.
fn seconds(text: &str) -> Option<&str> {
    let (whole, frac) = text.split_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(whole) && frac.len() == 3 && digits(frac)).then_some(text)
}

/// The session's log says its GPU device was lost.
pub(super) fn device_lost(dir: &Path) -> bool {
    device_lost_in(&log(&dir.join("session.log")).1)
}

/// The start of the session log (the GPU line) and its end (the last
/// warnings): a long session's log is not read whole for a report.
fn log(path: &Path) -> (String, String) {
    let read = |from_end: bool, limit: u64| -> std::io::Result<String> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        let start = if from_end { len.saturating_sub(limit) } else { 0 };
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(limit).read_to_end(&mut bytes)?;
        // A tail that begins halfway through a line drops that fragment.
        if start > 0
            && let Some(end) = bytes.iter().position(|&b| b == b'\n')
        {
            bytes.drain(..=end);
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    (read(false, LOG_HEAD).unwrap_or_default(), read(true, LOG_TAIL).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cpu_row_keeps_a_brand_readable_without_an_at_sign() {
        assert_eq!(
            cpu_label("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz (8 threads)"),
            "Intel(R) Core(TM) i7-9700K CPU 3.60GHz (8 threads)"
        );
        assert_eq!(cpu_label("KX-U6780A@2.7GHz (8 threads)"), "KX-U6780A 2.7GHz (8 threads)");
        assert_eq!(
            cpu_label("AMD Ryzen 9 9950X3D 16-Core Processor (32 threads)"),
            "AMD Ryzen 9 9950X3D 16-Core Processor (32 threads)"
        );
        assert_eq!(cpu_label("Intel(R) Xeon(R) CPU      E5-2670 | x"), "Intel(R) Xeon(R) CPU E5-2670 x");
    }

    #[test]
    fn the_open_files_row_is_rebuilt_from_the_census_s_own_line() {
        const OPEN: &str = "1024 of 1024 (sockets 812, sync files 3, files 209)";
        let at =
            |stamp: &str, level: &str, module: &str, text: &str| format!("[{stamp} {level} {module}] open files at the loss: {text}\n");
        let own = |stamp: &str, text: &str| at(stamp, "ERROR", "aurora_viewer::crash::open_files", text);
        assert_eq!(super::open_files_in(&own("t", OPEN)).as_deref(), Some(OPEN));
        // another module or level carrying the marker: nothing
        assert_eq!(super::open_files_in(&at("t", "WARN ", "aurora_viewer::chat", OPEN)), None);
        assert_eq!(
            super::open_files_in(&at("t", "INFO ", "aurora_viewer::crash::open_files", OPEN)),
            None
        );
        // a kind not named by open_files.rs, a word for a number: nothing
        assert_eq!(super::open_files_in(&own("t", "5 of 1024 (Alice Resident 5)")), None);
        assert_eq!(super::open_files_in(&own("t", "five of 1024 (sockets 5)")), None);
        assert_eq!(super::open_files_in(&own("t", "5 of 1024 (sockets 5) secret")), None);
        assert_eq!(
            super::open_files_in(&own("t", "7 of unknown (pipes 7)")).as_deref(),
            Some("7 of unknown (pipes 7)")
        );
        // the loss that began the end, not a recovery's a second later
        let chain = own("2026-11-19T10:00:00Z", OPEN) + &own("2026-11-19T10:00:01Z", "300 of 1024 (files 300)");
        assert_eq!(super::open_files_in(&chain).as_deref(), Some(OPEN));
    }

    use super::*;

    #[test]
    fn operating_system_gpu_evidence_is_labeled_and_redacted() {
        let linux = os_gpu_event_summary(
            "collected: 2 matching kernel records",
            "[private timestamp] amdgpu ring timeout at PRIVATE_PATH\nDRM reset for resident PRIVATE_NAME",
        );
        assert!(linux.contains("amdgpu timeout"));
        assert!(linux.contains("DRM reset"));
        assert!(!linux.contains("PRIVATE_PATH"));
        assert!(!linux.contains("PRIVATE_NAME"));

        let windows = os_gpu_event_summary(
            "collected: 2 Windows GPU reset events in the time window",
            "Display 4101 at 2026-11-04T10:00:00.000Z\nLiveKernelEvent 141 at 2026-11-04T10:00:01.000Z\nRaw PRIVATE MESSAGE",
        );
        assert!(windows.contains("Display 4101 at 2026-11-04T10:00:00+00:00"));
        assert!(windows.contains("LiveKernelEvent 141 at 2026-11-04T10:00:01+00:00"));
        assert!(!windows.contains("PRIVATE"));
    }

    #[test]
    fn os_status_accepts_only_known_collected_and_unavailable_forms() {
        for status in [
            "collected: no matching records",
            "collected (partial): one channel failed",
            "collected (incomplete): query reached cap",
            "not collected: query unavailable",
        ] {
            assert!(os_gpu_status_known(status), "{status}");
        }
        assert!(!os_gpu_status_known("collected arbitrary private text"));
    }

    #[test]
    fn partial_and_incomplete_os_event_statuses_keep_collected_records() {
        for status in [
            "collected (partial): 1 Windows GPU reset event; one event channel unavailable",
            "collected (incomplete): 60 Windows GPU reset events; query reached the record cap",
        ] {
            let (dir, record) = session();
            std::fs::write(dir.join("os-gpu-events.status"), status).unwrap();
            std::fs::write(dir.join("os-gpu-events.txt"), "Display 4101 at 2026-11-04T10:00:00.000Z").unwrap();
            let body = build_at(&record, &dir, None).body;
            assert!(body.contains(status), "{body}");
            assert!(body.contains("Display 4101 at 2026-11-04T10:00:00+00:00"), "{body}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn windows_end_records_are_published_as_fixed_rows() {
        let (dir, record) = session();
        std::fs::write(
            dir.join(super::super::windows_end::FILE),
            "restart 60 bugcheck 116\nfault c0000409 nvoglv64.dll 32.0.15.6094 1a2b3c -1\nfastfail 7\nJane Doe at C:\\Users\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        for expected in [
            "| Windows restart | Windows started again 60 s after the last sign of life; its records give bugcheck 0x116 (VIDEO_TDR_FAILURE) |",
            "| Windows error record | 0xC0000409 in nvoglv64.dll 32.0.15.6094 at +0x1a2b3c, fast fail code 7 (fatal application exit), recorded 1 s before the end |",
        ] {
            assert!(body.contains(expected), "missing {expected:?} in\n{body}");
        }
        assert!(!body.contains("Jane"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
        // none without the file
        let (dir, record) = session();
        let body = build_at(&record, &dir, None).body;
        for row in ["| Windows restart |", "| Windows error record |", "| Windows hang record |"] {
            assert!(!body.contains(row), "{body}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn session() -> (std::path::PathBuf, super::super::Record) {
        let dir = std::env::temp_dir().join(format!("aurora-crash-summary-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let record = super::super::Record {
            schema: 1,
            pid: 1,
            process_started: 2,
            started_unix: 1000,
            version: "0.7.1+3.gabcdef".into(),
            commit: "abcdef0123".into(),
            profile: "release".into(),
            language: "fr".into(),
            font: "Inter".into(),
            font_scale: 1.0,
            theme: Default::default(),
            log_path: dir.join("PRIVATE_LOG_PATH.log"),
            demo: false,
            os: "Windows 11 Pro (26200, x86_64)".into(),
            cpu: "Intel(R) Core(TM) i9-14900KF (32 threads)".into(),
            pc_ram_mb: 65_441,
            crash_reports: Default::default(),
        };
        (dir, record)
    }

    const NATIVE: &str = "Native exception 0xC0000005\nFault address: 0x00007FF6A1B2C3D4\nNative stack (addresses):\n00: 0x00007ffb12345678\n01: 0x00007FF6A1B2C3D4\nFault: aurora_viewer+0x1b2c3d4\nNative stack (modules):\n00: KERNELBASE+0x5678\n01: aurora_viewer+0x1b2c3d4\n02: ?\n03: nvoglv64+0x9abc\nModules:\nKERNELBASE id=0123456789ABCDEF0123456789ABCDEF1 code=6712ABCD3f0000\naurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000\nnvoglv64 code=65000000200000\n";

    const NOTICE: &str = "[t WARN  aurora_render::main_thread] GPU: no discrete GPU visible to Vulkan: on a hybrid PC";

    #[test]
    fn the_notice_about_the_cards_does_not_stand_for_the_card() {
        let log = format!(
            "{NOTICE}\n[t INFO  aurora_render::main_thread] GPU: Intel(R) Iris(R) Xe Graphics (Vulkan, driver Intel Corporation 101.7092)\n"
        );
        assert_eq!(
            gpu_in(&log),
            Some("Intel(R) Iris(R) Xe Graphics (Vulkan, driver Intel Corporation 101.7092)")
        );
        assert_eq!(gpu_notice_in(&log), Some("no discrete GPU visible to Vulkan: on a hybrid PC"));
        // a recovery that later opened the software renderer: its warning
        // belongs to another device than the GPU row's
        let later = format!(
            "{log}[t WARN  aurora_render::main_thread] GPU: {}\n",
            aurora_render::adapter_choice::Software::NoGpu { asked: None }.log_line()
        );
        assert_eq!(gpu_notice_in(&later), Some("no discrete GPU visible to Vulkan: on a hybrid PC"));
    }

    /// The pass kept for other sessions' reports: a recovery can open another
    /// card than the one lost, and nobody knows then whose pass it is.
    #[test]
    fn a_session_that_opened_two_cards_names_none_for_its_pass() {
        let (dir, record) = session();
        super::super::save(&dir, &record).unwrap();
        let opened = |card: &str| format!("[t INFO  aurora_render::main_thread] GPU: {card}\n");
        let nvidia = "NVIDIA One (Vulkan, driver 1, memory 8192 MB)";
        let again = "NVIDIA One (Vulkan, driver 1, memory 8190 MB)";
        let intel = "Intel Two (Vulkan, driver 2, memory 8192 MB)";
        // past the head of the log, and before its tail
        let quiet = "[t INFO  viewer] nothing about the card\n".repeat(10_000);
        // another's words in the log are no card
        let quiet = format!("{quiet}[t INFO  aurora_viewer::app] alert: [x] GPU: anything\n");
        let on = |log: String| {
            std::fs::write(dir.join("session.log"), log).unwrap();
            viewer_and_card(&dir).unwrap()
        };
        let one = on([opened(nvidia), quiet.clone(), opened(again), quiet.clone()].concat());
        assert!(one.ends_with(", NVIDIA One (Vulkan, driver 1, memory 8192 MB)"), "{one}");
        let two = on([opened(nvidia), quiet.clone(), opened(intel), quiet].concat());
        assert!(two.ends_with(", more than one card or driver"), "{two}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_software_renderer_drawing_is_the_notice_and_names_the_stall() {
        // #3740: the HD 5500 failed to open, llvmpipe drew
        let (dir, record) = session();
        std::fs::write(
            dir.join("session.log"),
            format!(
                "{NOTICE}\n[t WARN  aurora_render::main_thread] GPU adapter 0 (Intel(R) HD Graphics 5500 (BDW GT2)) could not be opened: device request failed: the GPU driver lacks descriptor indexing (texture binding arrays)\n[t WARN  aurora_render::main_thread] GPU: drawing on the CPU (software renderer): Intel(R) HD Graphics 5500 (BDW GT2) could not be opened: device request failed: the GPU driver lacks descriptor indexing (texture binding arrays)\n[t INFO  aurora_render::main_thread] GPU: llvmpipe (LLVM 19.1.7, 256 bits) (Vulkan, driver llvmpipe Mesa 25.0.7)\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join("gpu-stall.txt"), super::super::watchdog::stall_header(9, None, true)).unwrap();
        let body = build_at(&record, &dir, None).body;
        for expected in [
            "| GPU | llvmpipe (LLVM 19.1.7, 256 bits) (Vulkan, driver llvmpipe Mesa 25.0.7) |",
            "| GPU notice | drawing on the CPU (software renderer) Intel(R) HD Graphics 5500 (BDW GT2) could not be opened the GPU driver lacks descriptor indexing (texture binding arrays) |",
            "| GPU not responding | noticed after 9 s, the window still answering; no GPU hung: the CPU was drawing the frames (software renderer) |",
        ] {
            assert!(body.contains(expected), "missing {expected:?} in\n{body}");
        }
        // a reset gave the viewer a graphics card back before the stall: the
        // stall's own line says who drew, not the start's notice
        std::fs::write(dir.join("gpu-stall.txt"), super::super::watchdog::stall_header(9, None, false)).unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains("| GPU not responding | noticed after 9 s (how long the GPU hung is unknown), the window still answering |"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stall_after_a_reset_to_the_software_renderer_says_the_cpu_drew() {
        // the start had a graphics card (no notice); a reset fell back to
        // the software renderer, and the stall came after; the setup line
        // and the stacks around the renderer's line change nothing
        let (dir, record) = session();
        let header = super::super::watchdog::stall_header(9, Some("2 s of it, all over"), true);
        std::fs::write(dir.join("gpu-stall.txt"), format!("{header}\nThread: render\n  0x0\n")).unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains("| GPU not responding | noticed after 9 s, the window still answering; the render thread's setup: 2 s of it, all over; no GPU hung: the CPU was drawing the frames (software renderer) |"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_crash_gpu_row_shows_apu_dedicated_and_shared_memory() {
        let (dir, record) = session();
        std::fs::write(
            dir.join("session.log"),
            "[t INFO  aurora_render::main_thread] GPU: AMD Radeon Graphics (Vulkan, driver AMD 1.2, memory 512 MB dedicated + 7800 MB shared)\n",
        )
        .unwrap();
        let body = build(&record, &dir).body;
        assert!(body.contains("| GPU | AMD Radeon Graphics (Vulkan, driver AMD 1.2, memory 512 MB dedicated + 7800 MB shared) |"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_crash_while_the_device_opens_names_the_card_from_the_adapters() {
        let adapter = |i: u32, what: &str| format!("[t INFO  aurora_render::main_thread] GPU adapter {i}: {what}\n");
        // only an integrated GPU, with the notice before the card is opened
        let log = format!(
            "{}{NOTICE}\n",
            adapter(0, "Intel(R) UHD Graphics (integrated, 32678 MB, can present)")
        );
        assert_eq!(gpu_in(&log), Some("Intel(R) UHD Graphics (integrated, 32678 MB, can present)"));
        // the discrete card that can present, as adapter_choice.rs picks it
        let log = format!(
            "{}{}{}",
            adapter(0, "Intel(R) UHD Graphics (integrated, 512 MB, can present)"),
            adapter(1, "NVIDIA One (discrete, 4096 MB, cannot present to the window)"),
            adapter(2, "NVIDIA Two (discrete, 8192 MB, can present)"),
        );
        assert_eq!(gpu_in(&log), Some("NVIDIA Two (discrete, 8192 MB, can present)"));
        // none can present: still a name
        let log = adapter(0, "Intel(R) UHD Graphics (integrated, 512 MB, cannot present to the window)");
        assert_eq!(
            gpu_in(&log),
            Some("Intel(R) UHD Graphics (integrated, 512 MB, cannot present to the window)")
        );
        assert_eq!(gpu_in("[t INFO  viewer] nothing about the card\n"), None);
    }

    #[test]
    fn a_refused_window_has_its_own_title_and_other_failures_stay_private() {
        let (dir, record) = session();
        std::fs::write(dir.join("failure.txt"), super::super::WINDOW_REFUSED).unwrap();
        let summary = build(&record, &dir);
        assert_eq!(summary.title, "Crash: window refused by the graphics driver (0.7.1+3.gabcdef)");
        assert!(
            summary.body.contains("| Crash | Window refused by the graphics driver |"),
            "{}",
            summary.body
        );
        // an allocation that failed earlier and was handled is not the cause
        std::fs::write(dir.join("oom.txt"), OOM).unwrap();
        let summary = build(&record, &dir);
        assert_eq!(summary.title, "Crash: window refused by the graphics driver (0.7.1+3.gabcdef)");
        assert!(!summary.body.contains("Out of memory ("), "{}", summary.body);
        std::fs::remove_file(dir.join("oom.txt")).unwrap();
        // any other failure: the kind alone, never its text
        std::fs::write(dir.join("failure.txt"), "Viewer startup / event loop error: PRIVATE_TEXT").unwrap();
        let summary = build(&record, &dir);
        assert_eq!(summary.title, "Crash: startup or event loop failure (0.7.1+3.gabcdef)");
        assert!(!summary.body.contains("PRIVATE_TEXT"), "{}", summary.body);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_device_lost_at_startup_has_its_own_title_and_says_why() {
        let (dir, record) = session();
        std::fs::write(dir.join("gpu-lost.txt"), super::super::GPU_LOST_AT_START).unwrap();
        std::fs::write(
            dir.join("session.log"),
            format!(
                "{NOTICE}\n[t INFO  aurora_render::main_thread] GPU descriptors: 1048576 in an array, 200 sampled per stage, 1048576 in all pools, 16384 texture pages\n[t INFO  aurora_render::main_thread] GPU: Intel(R) Iris(R) Xe Graphics (Vulkan, driver Intel Corporation 101.7092)\n[t ERROR aurora_render::main_thread] GPU device lost (Unknown): Out of memory\n"
            ),
        )
        .unwrap();
        let summary = build(&record, &dir);
        assert_eq!(summary.title, "Crash: GPU device lost at startup (0.7.1+3.gabcdef)");
        assert_eq!(
            summary.gpu.as_deref(),
            Some("Intel(R) Iris(R) Xe Graphics (Vulkan, driver Intel Corporation 101.7092)")
        );
        for expected in [
            "| Crash | GPU device lost at startup |",
            "| GPU notice | no discrete GPU visible to Vulkan",
            "| GPU descriptors | 1048576 in an array, 200 sampled per stage, 1048576 in all pools, 16384 texture pages |",
        ] {
            assert!(summary.body.contains(expected), "{expected} missing from {}", summary.body);
        }
        // a loss in a running session stays the plain kind
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        assert_eq!(build(&record, &dir).title, "Crash: GPU device lost (0.7.1+3.gabcdef)");
        // the work the GPU had in hand (aurora-render device_lost.rs): a row
        std::fs::write(
            dir.join("session.log"),
            format!(
                "{NOTICE}\n[t ERROR aurora_render::main_thread] GPU device lost (Unknown): reset\n[t ERROR aurora_render::main_thread] GPU work at the loss: last submission frame 601, 1.101 s before, not finished, frame 599 finished 1.103 s before, a hang (the driver reset the card while that frame ran)\n"
            ),
        )
        .unwrap();
        let body = build(&record, &dir).body;
        assert!(
            body.contains("| GPU work at the loss | last submission frame 601, 1.101 s before, not finished, frame 599 finished 1.103 s before, a hang (the driver reset the card while that frame ran); noticed after about 1 s (detection latency; actual hang duration unknown) |"),
            "{body}"
        );
    }

    /// The row comes from the renderer's own line only, rebuilt from its
    /// numbers and fixed words: a name logged by another module that
    /// carries the marker publishes nothing, a line that does not parse
    /// whole neither; of a session recovered then lost again, the first
    /// loss's line is the row and the later one follows it.
    #[test]
    fn the_gpu_work_row_is_rebuilt_from_the_renderer_s_own_lines() {
        const HANG: &str = "last submission frame 601, 1.101 s before, not finished, frame 599 finished 1.103 s before, a hang (the driver reset the card while that frame ran)";
        const FAULT: &str = "last submission frame 12, 0.008 s before, not finished, frame 11 finished 0.009 s before, a fault in the work of that frame (not a hang)";
        let own = |text: &str| format!("[t ERROR aurora_render::main_thread] GPU work at the loss: {text}\n");
        // another module's line carrying the marker in a name: nothing
        let injected = format!(
            "[t WARN  aurora_viewer::world::object_im_filtered] object named \"x] GPU work at the loss: {HANG}\" in a private region\n"
        );
        assert_eq!(gpu_work_in(&injected), None);
        assert_eq!(
            gpu_work_in(&format!("[t INFO  aurora_render::main_thread] GPU work at the loss: {HANG}\n")),
            None
        );
        // the renderer's line, rebuilt as it is
        let alone = |log: &str| gpu_work_in(log).map(|(first, later)| (first, later.is_none()));
        let expected_hang = format!("{HANG}; noticed after about 1 s (detection latency; actual hang duration unknown)");
        assert_eq!(alone(&own(HANG)), Some((expected_hang.clone(), true)));
        assert_eq!(alone(&own(FAULT)), Some((FAULT.to_owned(), true)));
        let no_completion = "last submission frame 0, 3.000 s before, not finished, none finished yet, a hang (the driver reset the card while that frame ran)";
        let expected_no_completion = format!("{no_completion}; noticed after about 1 s (detection latency; actual hang duration unknown)");
        assert_eq!(alone(&own(no_completion)), Some((expected_no_completion, true)));
        assert_eq!(
            alone(&own("nothing submitted yet (lost while starting)")),
            Some(("nothing submitted yet (lost while starting)".to_owned(), true))
        );
        // anything else in the line: nothing published
        for bad in [
            "last submission frame 601, 1.101 s before, not finished, frame 599 finished 1.103 s before, a hang in a private region",
            "last submission frame 601, 1.101 s before, not finished, frame 599 finished 1.103 s before, a hang (the driver reset the card while that frame ran) at a private region",
            "last submission frame six, 1.101 s before, not finished, none finished yet, a hang (the driver reset the card while that frame ran)",
            "last submission frame 601, 1.1 s before, not finished, none finished yet, a hang (the driver reset the card while that frame ran)",
            "a private region",
        ] {
            assert_eq!(gpu_work_in(&own(bad)), None, "{bad}");
        }
        // a recovered loss, then the fatal one: the first, then the later
        let twice = format!("{}{}", own(FAULT), own(HANG));
        assert_eq!(
            gpu_work_in(&twice),
            Some((FAULT.to_owned(), Some(format!("loss 2: {expected_hang}"))))
        );
    }

    /// A GPU that finished nothing while the render thread went on
    /// submitting (#3240): its hang ending names no frame, and is
    /// published as it is, without the watchdog's latency note: the viewer
    /// saw that hang itself, and its ending says so.
    #[test]
    fn a_stalled_gpu_s_hang_is_published() {
        const STALL: &str = "last submission frame 105, 0.005 s before, not finished, frame 100 finished 2.267 s before, a hang (the card had finished nothing for 0.5 s or more)";
        let own = format!("[t ERROR aurora_render::main_thread] GPU work at the loss: {STALL}\n");
        assert_eq!(gpu_work_in(&own), Some((STALL.to_owned(), None)));
    }

    /// The RX 9070 XT reports of 0.9.3 (#2238): a hang, then each
    /// recovery's new device lost before its first frame. The row is the
    /// hang; the recoveries' losses follow it. A loss more than five minutes
    /// before the next one (recovered then, long ago) is not part of the end.
    #[test]
    fn the_gpu_work_row_is_the_loss_that_began_the_end_not_the_recovery_s() {
        const HANG: &str = "last submission frame 34120, 1.204 s before, not finished, frame 34119 finished 1.211 s before, a hang (the driver reset the card while that frame ran)";
        const FAULT: &str = "last submission frame 12, 0.008 s before, not finished, frame 11 finished 0.009 s before, a fault in the work of that frame (not a hang)";
        const NONE: &str = "nothing submitted yet (lost while starting)";
        let at = |stamp: &str, text: &str| format!("[{stamp} ERROR aurora_render::main_thread] GPU work at the loss: {text}\n");
        let noted = "; noticed after about 1 s (detection latency; actual hang duration unknown)";
        let log = format!(
            "{}[2026-11-08T08:21:30.100Z WARN  aurora_render::renderer] GPU device lost\n{}{}",
            at("2026-11-08T07:40:00.000Z", FAULT),
            at("2026-11-08T08:21:31.000Z", HANG),
            at("2026-11-08T08:21:49.500Z", NONE),
        );
        assert_eq!(gpu_work_in(&log), Some((format!("{HANG}{noted}"), Some(format!("loss 2: {NONE}")))));
        // recovered once, lost again, the safe level's device lost at start
        let three = format!(
            "{}{}{}",
            at("2026-11-08T12:00:00.000Z", HANG),
            at("2026-11-08T12:00:07.000Z", FAULT),
            at("2026-11-08T12:00:13.000Z", NONE),
        );
        assert_eq!(
            gpu_work_in(&three),
            Some((format!("{HANG}{noted}"), Some(format!("loss 2: {FAULT} / loss 3: {NONE}"))))
        );
    }

    #[test]
    fn a_native_crash_publishes_module_offsets_from_the_fault_and_no_raw_address() {
        let (dir, record) = session();
        std::fs::write(dir.join("native.txt"), NATIVE).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0xC0000005").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1042").unwrap();
        std::fs::write(
            dir.join("session.log"),
            "[t INFO  aurora_render::main_thread] GPU: NVIDIA GeForce RTX 4070 (Vulkan, driver NVIDIA 581.57)\n[t WARN  aurora_net] timeout https://sim.example/cap/SECRET Alice Resident\n",
        )
        .unwrap();
        let summary = build(&record, &dir);
        assert_eq!(
            summary.title,
            "Crash: native exception 0xC0000005 at aurora_viewer+0x1b2c3d4 (0.7.1+3.gabcdef)"
        );
        let body = &summary.body;
        assert!(body.starts_with(MARKER));
        for expected in [
            "| Commit | abcdef0123 |",
            "| Session duration | 42 s |",
            "| System | Windows 11 Pro (26200, x86_64) |",
            "| CPU | Intel(R) Core(TM) i9-14900KF (32 threads) |",
            "| PC memory total (MB) | 65441 |",
            "| GPU | NVIDIA GeForce RTX 4070 (Vulkan, driver NVIDIA 581.57) |",
            "00 aurora_viewer+0x1b2c3d4\n01 ?\n02 nvoglv64+0x9abc\n",
            "aurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000",
            "nvoglv64 code=65000000200000",
            "WARN | aurora_net | timeout",
            "| Exit code | 0xC0000005 (access violation) |",
        ] {
            assert!(body.contains(expected), "missing {expected:?} in\n{body}");
        }
        // The exception filter's own frames, above the fault, are dropped.
        assert!(!body.contains("KERNELBASE+0x5678"), "{body}");
        for private in ["0x00007", "PRIVATE_LOG_PATH", "SECRET", "Alice", "Demo session"] {
            assert!(!body.contains(private), "leaked {private}:\n{body}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// As crash/native.rs writes a call to an address where no code is:
    /// the stack is unwound from the fault, so the address comes first,
    /// then the caller, with none of the exception filter's frames. The
    /// fault and its caller are written, raw and by module, before the
    /// frames below them are unwound; those follow in a part of their own.
    const NO_MODULE: &str = "Native exception 0xC0000005\nFault address: 0x000001F2A0B4C000\nNative stack (addresses):\n00: 0x000001F2A0B4C000\n01: 0x00007FF6A1B2C3D4\nFault: ?\nNative stack (modules):\n00: ?\n01: aurora_viewer+0x1b2c3d4\nModules:\naurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000\n";
    const NO_MODULE_BELOW: &str = "02: 0x00007FF6A1B00010\n03: 0x00007FFB12345678\nNative stack (modules):\n02: aurora_viewer+0x1b00010\n03: KERNEL32+0x5678\nModules:\nKERNEL32 id=0123456789ABCDEF0123456789ABCDEF1 code=6712ABCD3f0000\n";

    #[test]
    fn a_native_crash_in_no_module_publishes_the_code_that_called_it() {
        let (dir, record) = session();
        std::fs::write(dir.join("native.txt"), format!("{NO_MODULE}{NO_MODULE_BELOW}")).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0xC0000005").unwrap();
        let summary = build(&record, &dir);
        assert_eq!(summary.title, "Crash: native exception 0xC0000005 (0.7.1+3.gabcdef)");
        let body = &summary.body;
        assert!(
            body.contains("00 ?\n01 aurora_viewer+0x1b2c3d4\n02 aurora_viewer+0x1b00010\n03 KERNEL32+0x5678\n"),
            "{body}"
        );
        assert!(body.contains("aurora_viewer id=FEDCBA9876543210FEDCBA98765432101"), "{body}");
        assert!(body.contains("KERNEL32 id=0123456789ABCDEF0123456789ABCDEF1"), "{body}");
        assert!(!body.contains("0x000001F2") && !body.contains("0x00007FF"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_native_crash_in_no_module_keeps_its_caller_when_the_walk_below_fails() {
        // The unwind of the frames below faulted in the filter: the file
        // ends after the fault and its caller.
        let (dir, record) = session();
        std::fs::write(dir.join("native.txt"), NO_MODULE).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0xC0000005").unwrap();
        let body = build(&record, &dir).body;
        assert!(body.contains("00 ?\n01 aurora_viewer+0x1b2c3d4\n"), "{body}");
        assert!(body.contains("aurora_viewer id=FEDCBA9876543210FEDCBA98765432101"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `NO_MODULE` as a build that writes how the walk ended writes it:
    /// the line that says the walk began, before the stack.
    fn begun(native: &str) -> String {
        native.replacen(
            "\nNative stack (addresses):\n",
            "\nStack walk: started\nNative stack (addresses):\n",
            1,
        )
    }

    /// The `Stack walk` row of a native crash whose file is `native`.
    fn walk_row_of(native: &str) -> Option<String> {
        let (dir, record) = session();
        std::fs::write(dir.join("native.txt"), native).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0xC0000005").unwrap();
        let body = build(&record, &dir).body;
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            body.matches("| Stack walk |").count(),
            usize::from(body.contains("| Stack walk |")),
            "{body}"
        );
        body.lines()
            .find_map(|line| line.strip_prefix("| Stack walk | ")?.strip_suffix(" |").map(str::to_owned))
    }

    #[test]
    fn a_stack_that_began_with_no_end_is_published_as_cut_short() {
        assert_eq!(
            walk_row_of(&begun(NO_MODULE)).as_deref(),
            Some("cut short: the crash handler stopped while writing it")
        );
        // The handler stopped after the frames below, before the end line.
        assert_eq!(
            walk_row_of(&format!("{}{NO_MODULE_BELOW}", begun(NO_MODULE))).as_deref(),
            Some("cut short: the crash handler stopped while writing it")
        );
    }

    #[test]
    fn a_stack_published_with_how_its_walk_ended() {
        let whole = format!("{}{NO_MODULE_BELOW}", begun(NO_MODULE));
        assert_eq!(walk_row_of(&format!("{whole}Stack walk: finished\n")).as_deref(), Some("finished"));
        assert_eq!(
            walk_row_of(&format!("{whole}Stack walk: stopped early (frame base outside the stack)\n")).as_deref(),
            Some("stopped early: a frame base outside the stack")
        );
        // Fault and caller alone, the walk below ended at once.
        assert_eq!(
            walk_row_of(&format!("{}Stack walk: stopped early (frame in no module)\n", begun(NO_MODULE))).as_deref(),
            Some("stopped early: a frame in no module")
        );
    }

    #[test]
    fn a_stack_written_without_walk_lines_has_no_walk_row() {
        // A build before them: neither line, nothing said.
        assert_eq!(walk_row_of(NO_MODULE), None);
        assert_eq!(walk_row_of(&format!("{NO_MODULE}{NO_MODULE_BELOW}")), None);
        assert_eq!(walk_row_of(NATIVE), None);
        // An end line that is none of ours is not read as one.
        assert_eq!(walk_row_of(&format!("{NO_MODULE}Stack walk: done\n")), None);
    }

    #[test]
    fn the_first_end_line_ends_the_stack() {
        let stack = Stack::parse(&format!("{}Stack walk: finished\nModules:\nlater code=2\n", begun(NO_MODULE)));
        assert_eq!(stack.walk, Walk::Ended(WalkEnd::Finished));
        assert_eq!(stack.frames, ["?", "aurora_viewer+0x1b2c3d4"]);
        assert_eq!(stack.fault.as_deref(), None);
        // Nothing after the end line is this stack's.
        assert_eq!(stack.modules.len(), 1);
        let stack = Stack::parse("Stack walk: finished\nStack walk: started\n");
        assert_eq!(stack.walk, Walk::Ended(WalkEnd::Finished));
    }

    /// `panic.txt` is appended to: a background panic can leave the viewer
    /// running until a second one.
    #[test]
    fn a_panic_message_s_marker_lines_are_quoted_and_leave_the_stack_whole() {
        let message = "panicked at a.rs:1:2:\ncontext\nStack walk: finished\nStack walk: started\nRust panic: earlier\nFault: aurora_viewer+0x9\nNative stack (modules):\nModules:\r\nlast line";
        let stack = "Stack walk: started\nNative stack (modules):\n00: aurora_viewer+0x2000\n01: aurora_viewer+0x3000\nModules:\naurora_viewer code=1\nStack walk: finished\n";
        let quoted = quoted_message(message);
        assert!(
            quoted.starts_with("panicked at a.rs:1:2:\ncontext\n  Stack walk: finished\n  Stack walk: started\n"),
            "{quoted}"
        );
        assert!(quoted.ends_with("\n  Modules:\r\nlast line"), "{quoted}");
        let parsed = Stack::parse(&format!("Rust panic: {quoted}\n{stack}"));
        assert_eq!(parsed.walk, Walk::Ended(WalkEnd::Finished));
        assert_eq!(parsed.frames, ["aurora_viewer+0x2000", "aurora_viewer+0x3000"]);
        assert_eq!(parsed.modules.len(), 1);
        assert_eq!(parsed.fault, None);
        // Written as it stands, the message would end the stack before it began.
        let raw = Stack::parse(&format!("Rust panic: {message}\n{stack}"));
        assert!(raw.frames.is_empty(), "{:?}", raw.frames);
        // A message with no such line is written unchanged.
        let plain = "panicked at a.rs:1:2:\nboom (os error 5)";
        assert_eq!(quoted_message(plain), plain);
    }

    #[test]
    fn only_the_first_panic_s_frames_and_walk_are_read() {
        let first = "Rust panic: panicked at a.rs:1:2:\nboom\nStack walk: started\nNative stack (modules):\n00: aurora_viewer+0x1000\nModules:\naurora_viewer code=1\nStack walk: stopped early (frame in no module)\n";
        let second = "Rust panic: panicked at b.rs:3:4:\nagain\nStack walk: started\nNative stack (modules):\n00: aurora_viewer+0x2000\n01: aurora_viewer+0x3000\n02: aurora_viewer+0x4000\nModules:\naurora_viewer code=1\nStack walk: finished\n";
        let stack = Stack::parse(&format!("{first}{second}"));
        assert_eq!(stack.walk, Walk::Ended(WalkEnd::NoModule));
        assert_eq!(stack.frames, ["aurora_viewer+0x1000"]);
        // A first panic with no end line (its write failed, or the process
        // ended in it) stays cut short and keeps only its own frames, after
        // its modules or in the middle of its frames.
        for cut in [
            first.replace("Stack walk: stopped early (frame in no module)\n", ""),
            first.replace(
                "Modules:\naurora_viewer code=1\nStack walk: stopped early (frame in no module)\n",
                "",
            ),
        ] {
            let stack = Stack::parse(&format!("{cut}{second}"));
            assert_eq!(stack.walk, Walk::CutShort, "{cut}");
            assert_eq!(stack.frames, ["aurora_viewer+0x1000"], "{cut}");
        }
        // Without walk lines (an older build), the second header ends the
        // first panic too.
        let older = |text: &str| {
            text.lines()
                .filter(|line| !line.starts_with("Stack walk: "))
                .map(|line| format!("{line}\n"))
                .collect::<String>()
        };
        let stack = Stack::parse(&format!("{}{}", older(first), older(second)));
        assert_eq!(stack.walk, Walk::Unknown);
        assert_eq!(stack.frames, ["aurora_viewer+0x1000"]);
        assert_eq!(stack.modules.len(), 1);
        // A panic's message is written as it stands: a line of it that reads
        // like a header, before the stack, is the message, not a new record.
        for text in [second.to_owned(), older(second)] {
            let quoted = text.replacen("again\n", "again\nRust panic: previous operation failed\n", 1);
            let stack = Stack::parse(&quoted);
            assert_eq!(
                stack.frames,
                ["aurora_viewer+0x2000", "aurora_viewer+0x3000", "aurora_viewer+0x4000"],
                "{quoted}"
            );
            assert_eq!(stack.modules.len(), 1, "{quoted}");
        }
        let quoted = second.replacen("again\n", "again\nRust panic: previous operation failed\n", 1);
        assert_eq!(Stack::parse(&quoted).walk, Walk::Ended(WalkEnd::Finished));
        // The start line is not part of the message.
        assert_eq!(
            panic_os_error("Rust panic: panicked at a.rs:1:2:\nboom\nStack walk: started\n(os error 5)\n"),
            None
        );
    }

    #[test]
    fn a_walk_cut_short_before_its_first_frame_is_still_published() {
        let header = "Native exception 0xC0000005\nFault address: 0x0000000000000000\nStack walk: started\n";
        let cut = Some("cut short: the crash handler stopped while writing it");
        assert_eq!(walk_row_of(header).as_deref(), cut);
        assert_eq!(
            walk_row_of(&format!("{header}Native stack (addresses):\n00: 0x0000000000000000\n")).as_deref(),
            cut
        );
        // A thread's stack in its place publishes its own walk.
        let (dir, record) = session();
        std::fs::write(dir.join("native.txt"), header).unwrap();
        let freeze = FREEZE.replacen("\nThread: aurora-render\n", "\nStack walk: finished\nThread: aurora-render\n", 1);
        std::fs::write(dir.join("freeze.txt"), freeze).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0xC0000005").unwrap();
        let body = build(&record, &dir).body;
        std::fs::remove_dir_all(dir).unwrap();
        assert!(body.contains("| Stack walk | finished |\n"), "{body}");
        assert!(!body.contains("| Stack walk | cut short"), "{body}");
    }

    #[test]
    fn every_walk_row_starts_with_the_words_the_triage_reads() {
        let mut rows: Vec<_> = WalkEnd::ALL
            .into_iter()
            .map(Walk::Ended)
            .chain([Walk::CutShort])
            .filter_map(walk_row)
            .collect();
        assert_eq!(rows.len(), WalkEnd::ALL.len() + 1);
        for row in &rows {
            let head = row.split_once(": ").map_or(*row, |(head, _)| head);
            assert!(matches!(head, "finished" | "cut short" | "stopped early"), "{row}");
            assert!(row.bytes().all(|b| b.is_ascii_lowercase() || b" :-".contains(&b)), "{row}");
        }
        assert_eq!(walk_row(Walk::Ended(WalkEnd::Finished)), Some("finished"));
        assert_eq!(walk_row(Walk::Unknown), None);
        rows.sort_unstable();
        rows.dedup();
        assert_eq!(rows.len(), WalkEnd::ALL.len() + 1);
    }

    #[test]
    fn a_frozen_session_publishes_the_walk_of_the_main_thread() {
        let (dir, record) = session();
        let freeze = FREEZE.replacen(
            "\nThread: aurora-render\n",
            "\nStack walk: stopped early (frame base outside the stack)\nThread: aurora-render\n",
            1,
        );
        let freeze = freeze.replacen("\nThread: Private Name\n", "\nStack walk: finished\nThread: Private Name\n", 1);
        std::fs::write(dir.join("freeze.txt"), freeze).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0x00000001").unwrap();
        let body = build(&record, &dir).body;
        std::fs::remove_dir_all(dir).unwrap();
        assert!(
            body.contains("| Stack walk | stopped early: a frame base outside the stack |\n"),
            "{body}"
        );
        assert!(!body.contains("| Stack walk | finished |"), "{body}");
        assert!(body.contains("### Stack (aurora-render thread)"), "{body}");
    }

    /// A Linux `native.txt` (crash/linux.rs): the handler's frames and the
    /// signal trampoline above the fault, build IDs as module identities.
    const SIGNAL: &str = "Native signal 11 (SIGSEGV)\nSignal code: 1\nFault address: 0x7f0012345000\nNative stack (addresses):\n00: 0x5612aa001000\n01: 0x7f00aa0451d0\n02: 0x5612aa1b2c3d\nFault: aurora-viewer+0x1b2c3d\nNative stack (modules):\n00: aurora-viewer+0x1000\n01: libc.so.6+0x451d0\n02: aurora-viewer+0x1b2c3d\n03: libvulkan_radeon.so+0x9abc\nModules:\naurora-viewer id=0403020106050807090A0B0C0D0E0F100 code=0102030405060708090a0b0c0d0e0f1011121314\nlibc.so.6 id=AABBCCDD11223344556677889900AABB0 code=ddccbbaa443322116677889900aabbccddeeff00\nlibvulkan_radeon.so id=0403020106050807090A0B0C0D0E0F100 code=0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20\n";

    #[test]
    fn a_linux_signal_publishes_its_name_and_module_offsets_from_the_fault() {
        let (dir, record) = session();
        std::fs::write(dir.join("native.txt"), SIGNAL).unwrap();
        let summary = build(&record, &dir);
        assert_eq!(
            summary.title,
            "Crash: native signal SIGSEGV at aurora-viewer+0x1b2c3d (0.7.1+3.gabcdef)"
        );
        let body = &summary.body;
        for expected in [
            "| Crash | Native signal SIGSEGV (11) |",
            "00 aurora-viewer+0x1b2c3d\n01 libvulkan_radeon.so+0x9abc\n",
            "aurora-viewer id=0403020106050807090A0B0C0D0E0F100 code=0102030405060708090a0b0c0d0e0f1011121314",
            // A 32-byte build ID.
            "libvulkan_radeon.so id=0403020106050807090A0B0C0D0E0F100 code=0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20\n",
        ] {
            assert!(body.contains(expected), "missing {expected:?} in\n{body}");
        }
        // The handler's frames above the fault, and every raw address, stay out.
        for private in ["libc.so.6+0x451d0", "0x7f00", "0x5612"] {
            assert!(!body.contains(private), "leaked {private}:\n{body}");
        }
        // Only the fixed signal names are published.
        assert_eq!(native_signal("Native signal 11 (SIGSEGV)"), Some((11, "SIGSEGV")));
        assert_eq!(native_signal("Native signal 6 (SIGABRT)"), Some((6, "SIGABRT")));
        assert_eq!(native_signal("Native signal 11 (Alice)"), None);
        assert_eq!(native_signal("Native signal x (SIGSEGV)"), None);
        assert_eq!(native_signal("Native signal 11 (?)"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_panic_publishes_its_location_without_message_or_local_paths() {
        let (dir, mut record) = session();
        record.demo = true;
        std::fs::write(
            dir.join("panic.txt"),
            "Rust panic: panicked at C:\\Users\\Private Name\\Aurora\\crates\\aurora-viewer\\src\\app.rs:120:9:\nresident Alice Resident said PRIVATE_MESSAGE\n   0: <unknown>\nNative stack (modules):\n00: aurora_viewer+0x1000\n01: aurora_viewer+0x2000\nModules:\naurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000\n",
        )
        .unwrap();
        let summary = build(&record, &dir);
        assert_eq!(
            summary.title,
            "Crash: Rust panic at crates/aurora-viewer/src/app.rs:120:9 (0.7.1+3.gabcdef)"
        );
        assert!(summary.body.contains("Location: `crates/aurora-viewer/src/app.rs:120:9`"));
        assert!(summary.body.contains("00 aurora_viewer+0x1000\n01 aurora_viewer+0x2000\n"));
        assert!(!summary.body.contains("Risk factors"));
        assert!(summary.body.contains("| Demo session | yes |"));
        for private in ["Users", "Private", "Alice", "PRIVATE_MESSAGE"] {
            assert!(!summary.body.contains(private), "leaked {private}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_panic_publishes_the_os_error_number_of_its_message_and_nothing_else() {
        let (dir, record) = session();
        std::fs::write(
            dir.join("panic.txt"),
            "Rust panic: panicked at C:\\Users\\Private Name\\.cargo\\registry\\src\\index.crates.io-1949cf8c6b5b557f\\tokio-1.54.1\\src\\runtime\\io\\driver.rs:207:9:\nunexpected error when polling the I/O driver: Os { code: 2, kind: PRIVATE_KIND, message: \"PRIVATE_MESSAGE 4242\" }\n   0: <unknown>\nNative stack (modules):\n00: aurora_viewer+0x1000\n",
        )
        .unwrap();
        let body = build(&record, &dir).body;
        // 2 is "not found" on Windows, Linux and macOS alike.
        assert!(
            body.contains("\n### Rust panic\n\nLocation: `tokio-1.54.1/src/runtime/io/driver.rs:207:9`\nOS error: `2 (NotFound)`\n"),
            "{body}"
        );
        for private in ["Private", "PRIVATE_KIND", "PRIVATE_MESSAGE", "4242", "polling"] {
            assert!(!body.contains(private), "leaked {private}:\n{body}");
        }
        // A panic with no location still gives its number.
        std::fs::write(dir.join("panic.txt"), "Rust panic: something else\nfailed (os error 2)\n").unwrap();
        let body = build(&record, &dir).body;
        assert!(body.contains("\n### Rust panic\n\nOS error: `2 (NotFound)`\n"), "{body}");
        // No number, no line.
        std::fs::write(dir.join("panic.txt"), "Rust panic: panicked at crates/a.rs:1:2:\nboom\n").unwrap();
        assert!(!build(&record, &dir).body.contains("OS error"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_os_error_number_is_read_from_the_first_panic_message_only() {
        for (panic, expected) in [
            (
                "Rust panic: panicked at a.rs:1:2:\nx: Os { code: 10022, kind: InvalidInput, message: \"m\" }\n",
                Some(10022),
            ),
            (
                "Rust panic: panicked at a.rs:1:2:\ncalled `Result::unwrap()` on an `Err` value: Os {\n    code: 5,\n",
                None,
            ),
            (
                "Rust panic: panicked at a.rs:1:2:\nx: Os { code: -2147024891, kind: Uncategorized, message: \"m\" }\n",
                Some(-2147024891),
            ),
            ("Rust panic: panicked at a.rs:1:2:\nAccess is denied. (os error 5)\n", Some(5)),
            // The last one of a line: the text before the error may quote the same words.
            (
                "Rust panic: panicked at a.rs:1:2:\nopen \"x (os error 5)\": No such file or directory (os error 2)\n",
                Some(2),
            ),
            (
                "Rust panic: panicked at a.rs:1:2:\nOs { code: 5, x: Os { code: 2, kind: NotFound, message: \"m\" }\n",
                Some(2),
            ),
            (
                "Rust panic: panicked at a.rs:1:2:\n(os error 5) Os { code: 2, kind: NotFound, message: \"m\" }\n",
                Some(2),
            ),
            ("Rust panic: panicked at a.rs:1:2:\n(os error 5) then (os error x)\n", None),
            // The last line that names one, for the same reason.
            (
                "Rust panic: panicked at a.rs:1:2:\nopen \"x (os error 5)\"\nNo such file or directory (os error 2)\n",
                Some(2),
            ),
            // The standard library's own shape, or nothing.
            ("Rust panic: panicked at a.rs:1:2:\nOs { code: 5, name: \"x\" }\n", None),
            ("Rust panic: panicked at a.rs:1:2:\nOs { code: 5 or 6, kind: X }\n", None),
            ("Rust panic: panicked at a.rs:1:2:\nOs { code: 99999999999, kind: X }\n", None),
            ("Rust panic: panicked at a.rs:1:2:\nOs { code: Alice, kind: X }\n", None),
            ("Rust panic: panicked at a.rs:1:2:\n(os error )\n", None),
            ("Rust panic: panicked at a.rs:1:2:\nboom\n", None),
            // The first line is the location, never a message.
            ("Rust panic: (os error 5)\n", None),
            // Past the message: the panic's stack, the module stack, a later panic.
            ("Rust panic: panicked at a.rs:1:2:\nboom\n   0: f (os error 5)\n", None),
            (
                "Rust panic: panicked at a.rs:1:2:\nboom\nNative stack (modules):\n(os error 5)\n",
                None,
            ),
            (
                "Rust panic: panicked at a.rs:1:2:\nboom\nRust panic: panicked at b.rs:1:2:\n(os error 5)\n",
                None,
            ),
            ("", None),
        ] {
            assert_eq!(panic_os_error(panic), expected, "{panic}");
        }
        assert_eq!(os_error_text(2), "2 (NotFound)");
    }

    #[test]
    fn panic_locations_keep_only_paths_inside_the_sources() {
        for (line, expected) in [
            (
                "Rust panic: panicked at crates/aurora-net/src/udp.rs:5:1:",
                Some("crates/aurora-net/src/udp.rs:5:1"),
            ),
            (
                "Rust panic: panicked at C:\\Users\\runneradmin\\.cargo\\registry\\src\\index.crates.io-1949cf8c6b5b557f\\wgpu-core-27.0.3\\src\\device\\mod.rs:40:12:",
                Some("wgpu-core-27.0.3/src/device/mod.rs:40:12"),
            ),
            (
                "Rust panic: panicked at /rustc/0123abcd/library/core/src/option.rs:2:3:",
                Some("library/core/src/option.rs:2:3"),
            ),
            ("Rust panic: panicked at D:\\private folder\\main.rs:1:2:", Some("main.rs:1:2")),
            ("Rust panic: panicked at src/a`b|c.rs:1:2:", None),
            ("Rust panic: panicked at src/main.rs:x:2:", None),
            ("Rust panic: something else", None),
        ] {
            assert_eq!(panic_location(line).as_deref(), expected, "{line}");
        }
    }

    #[test]
    fn malformed_stack_lines_end_their_section_instead_of_being_published() {
        let stack = Stack::parse(
            "Native stack (modules):\n00: good+0x10\n01: bad name+0x20\n02: later+0x30\nModules:\ngood id=ABC code=12\nbad|module code=1\nlater code=2\nFault: x+0xZZ\n",
        );
        assert_eq!(stack.frames, ["good+0x10"]);
        assert_eq!(stack.modules, ["good id=ABC code=12"]);
        assert_eq!(stack.fault, None);
    }

    #[test]
    fn an_empty_session_still_gives_a_report() {
        let (dir, mut record) = session();
        record.version = "| <b>".into();
        record.os.clear();
        record.cpu.clear();
        record.pc_ram_mb = 0;
        let summary = build(&record, &dir);
        assert_eq!(summary.title, "Crash: unexpected shutdown (b)");
        assert!(!summary.body.contains("### Stack"));
        assert!(!summary.body.contains("| System |"));
        assert!(!summary.body.contains("| CPU |"));
        assert!(!summary.body.contains("| PC memory total"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    const FREEZE: &str = "Freeze: no answer for 20 s\nThread: main\nNative stack (modules):\n00: ntdll+0x9d0e4\n01: aurora_viewer+0x5000\nModules:\nntdll id=0123456789ABCDEF0123456789ABCDEF1 code=1234ABCD1f8000\naurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000\nThread: aurora-render\nNative stack (modules):\n00: nvoglv64+0x9abc\n01: aurora_viewer+0x7000\nModules:\nnvoglv64 code=65000000200000\naurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000\nThread: Private Name\nNative stack (modules):\n00: secret+0x1\n";

    #[test]
    fn failed_restarts_are_named_by_fixed_words_and_nothing_else() {
        assert_eq!(gpu_restart_failures("", 1000), None);
        // a first start that failed and a second that worked: nothing gave up
        assert_eq!(
            gpu_restart_failures("1310 panicked again\n1312 retry\n", 1000).as_deref(),
            Some("1 (0 gave up): at 310 s, the renderer's start panicked on the new device, started again")
        );
        // the session ended in the wait before the second start: the report
        // does not say that start was made
        assert_eq!(
            gpu_restart_failures("1310 panicked again\n", 1000).as_deref(),
            Some("1 (0 gave up): at 310 s, the renderer's start panicked on the new device, the session ended before the next start")
        );
        // a retry line marks the failure before it only, and none alone
        assert_eq!(gpu_restart_failures("1312 retry\n", 1000), None);
        assert_eq!(
            gpu_restart_failures("1310 window end\n1312 retry\n1320 retry now\n", 1000).as_deref(),
            Some("1 (1 gave up): at 310 s, no new window, gave up")
        );
        // both starts failed: the recovery gave up
        assert_eq!(
            gpu_restart_failures("1310 device-lost again\n1312 retry\n1312 panicked end\n", 1000).as_deref(),
            Some(
                "2 (1 gave up): at 310 s, the new device was lost while the renderer started, started again; at 312 s, the renderer's start panicked on the new device, gave up"
            )
        );
        // a line that is not a time, one of the words and how it went on is
        // left out: no free text reaches the report
        assert_eq!(
            gpu_restart_failures(
                "1310 C:\\Users\\someone end\nsoon window end\n1400 device refused by NVIDIA\n1450 window\n1460 window end PRIVATE\n1500 memory-full end\n",
                1000
            )
            .as_deref(),
            Some("1 (1 gave up): at 500 s, video memory full, gave up")
        );
        // every word the viewer writes is read back
        for why in super::super::RestartFailure::ALL {
            let row = gpu_restart_failures(&format!("1001 {} end\n", why.word()), 1000);
            assert_eq!(row, Some(format!("1 (1 gave up): at 1 s, {}, gave up", why.text())), "{why:?}");
        }
        let many = "1001 window end\n".repeat(7);
        assert!(gpu_restart_failures(&many, 1000).is_some_and(|s| s.starts_with("7 (7 gave up): ") && s.ends_with(", …")));
    }

    /// The row is in the report of a session whose recovery gave up, and
    /// absent from one with no failed start.
    #[test]
    fn a_recovery_that_gave_up_is_a_row_of_its_report() {
        let (dir, record) = session();
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        assert!(!build(&record, &dir).body.contains("Renderer restarts that failed"));
        std::fs::write(
            dir.join("gpu-restart-failed.txt"),
            format!(
                "{0} panicked again\n{1} retry\n{1} panicked end\n",
                record.started_unix + 40,
                record.started_unix + 42
            ),
        )
        .unwrap();
        let body = build(&record, &dir).body;
        assert!(
            body.contains("| Renderer restarts that failed | 2 (1 gave up): at 40 s, the renderer's start panicked on the new device, started again; at 42 s, the renderer's start panicked on the new device, gave up |"),
            "{body}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recoveries_are_counted_with_when_and_how_and_nothing_else() {
        assert_eq!(gpu_recoveries("", 1000), None);
        assert_eq!(
            gpu_recoveries("1120 812 same\n1300 790 safe\n", 1000).as_deref(),
            Some("2: at 120 s (812 ms), at 300 s (790 ms, safe graphics)")
        );
        // a line that is not the viewer's is left out, never published
        assert_eq!(
            gpu_recoveries("1120 812 same\nC:\\Users\\someone 1 safe\n1130 800 other\n", 1000).as_deref(),
            Some("1: at 120 s (812 ms)")
        );
        let many = "1100 800 same\n".repeat(7);
        assert!(gpu_recoveries(&many, 1000).is_some_and(|s| s.starts_with("7: ") && s.ends_with(", …")));
    }

    #[test]
    fn state_values_outside_the_fixed_words_are_not_published() {
        for private in [
            "Private Place",
            "/home/someone",
            "shadows3,secret",
            "VK_LAYER_OBS_HOOK",
            "",
            "ao-gtao2,",
        ] {
            assert_eq!(state_value(private), None, "{private:?}");
        }
    }

    /// A session that ended before its meshes were counted once does not
    /// read as one that held none.
    #[test]
    fn mesh_assets_not_counted_yet_are_not_a_zero() {
        let row = |meshes| {
            let (dir, record) = session();
            let mut state = String::new();
            let noted = super::super::watchdog::State {
                meshes,
                ..Default::default()
            };
            noted.lines(&mut state);
            std::fs::write(dir.join("alive.txt"), state).unwrap();
            let body = build_at(&record, &dir, Some(10)).body;
            std::fs::remove_dir_all(dir).unwrap();
            body.lines()
                .find_map(|l| l.strip_prefix("| Mesh assets in memory (count / MB / MB nothing uses any more) | "))
                .map(str::to_owned)
        };
        assert_eq!(row(None).as_deref(), Some("not counted yet |"));
        assert_eq!(row(Some((0, 0, 0))).as_deref(), Some("0/0/0 |"));
    }

    /// #6989: a window whose images time out says so in the last state; one
    /// that never missed any has no row.
    #[test]
    fn window_images_that_timed_out_have_a_row_only_when_there_were_some() {
        let row = |image_timeouts| {
            let (dir, record) = session();
            let mut state = String::new();
            let noted = super::super::watchdog::State {
                image_timeouts,
                ..Default::default()
            };
            noted.lines(&mut state);
            std::fs::write(dir.join("alive.txt"), state).unwrap();
            let body = build_at(&record, &dir, Some(10)).body;
            std::fs::remove_dir_all(dir).unwrap();
            body.lines().find(|l| l.contains("images timed out")).map(str::to_owned)
        };
        assert_eq!(row((0, 0)), None);
        // the misses are over, the report still has them
        assert_eq!(
            row((0, 31)).as_deref(),
            Some("| Window images timed out, 1 s each (in 10 s / since the start) | 0/31 |")
        );
    }

    #[test]
    fn a_session_ended_frozen_publishes_both_threads_and_its_last_state() {
        let (dir, record) = session();
        std::fs::write(dir.join("freeze.txt"), FREEZE).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0x00000001").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        std::fs::write(dir.join("vulkan-layers.txt"), "VK_LAYER_OBS_HOOK,VK_LAYER_NV_optimus\n").unwrap();
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1098\nresponsive=1075\nram_mb=5120\nprivate_mb=7300\nallocator_mb=5200\nmeshes=11900/4609/4033\npc_ram_mb=210/16384\npc_commit_mb=24500/24576\nscreen=world\nfps=0.4\nwindow=1920x1080\npreset=high\nvram_mb=5800/6000\nvram_headroom_60s_mb=-512\ntexture_pressure=7/7\nobjects=4200\nswapchain_10s=37\nregion_name=Private Place\neffects=shadows3,contact-shadows,ao-gtao2,aa-smaa,scale100,draw192\nwindow_state=background\ngpu_ms=12.5\ngpu_peak_ms=2400.0\ngpu_peak_pass=effects\nuploads=12/34.5\nsession_s=45\nregion_s=20\nloading=12/3/40\ngpu_peak_ao_contact=20.5/2100.0\nlayers=VK_LAYER_OLD_NOTE\nloss_reason=unknown\nloss_cause=device-lost\nloss_seen_by=callback\nstall_ms=2300\nother_viewers=2/1\ncard_used_mb=6100\ncard_others_mb=3200\nweb_pages=2/12/185\nlayers_note=/home/someone\n",
        )
        .unwrap();
        let summary = build_at(&record, &dir, Some(10));
        assert_eq!(summary.title, "Crash: freeze (0.7.1+3.gabcdef)");
        let body = &summary.body;
        for expected in [
            "| Crash | Freeze |",
            "| Exit code | 0x00000001 (ended from outside, as by Task Manager, or exit(1)) |",
            "| Session duration | 100 s |",
            "| Window | not answering for the last 30 s |",
            "### Stack\n\n```text\n00 ntdll+0x9d0e4\n01 aurora_viewer+0x5000\n```",
            "### Stack (aurora-render thread)\n\n```text\n00 nvoglv64+0x9abc\n01 aurora_viewer+0x7000\n```",
            "| Memory committed by the viewer (MB) | 7300 |",
            "| Of it, by the viewer's own allocator (MB) | 5200 |",
            "| Mesh assets in memory (count / MB / MB nothing uses any more) | 11900/4609/4033 |",
            "| PC memory available / total (MB) | 210/16384 |",
            "| PC memory committed by all programs / limit (MB) | 24500/24576 |",
            "| Video memory used / budget (MB) | 5800/6000 |",
            "| Video memory headroom, tightest in 60 s (MB) | -512 |",
            "| Texture memory pressure | 7/7 |",
            "| Window size | 1920x1080 |",
            "| Screen | world |",
            "| Swapchain recreations in 10 s (up to a GPU loss) | 37 |",
            "| Effects on (graphics switches) | shadows3,contact-shadows,ao-gtao2,aa-smaa,scale100,draw192 |",
            "| Window state | background |",
            "| Longest GPU frame in 10 s (ms, up to a GPU loss) | 2400.0 |",
            "| Heaviest pass of that frame | effects |",
            "| Seconds since the login began | 45 |",
            "| Still loading (textures in flight / awaiting upload / geometry) | 12/3/40 |",
            "| Vulkan layers installed | VK_LAYER_OBS_HOOK,VK_LAYER_NV_optimus |",
            "| GPU loss: first seen by | callback |",
            "| GPU held the render thread past 2 s, longest (ms) | 2300 |",
            "| Ambient occlusion / contact shadows of that frame (ms) | 20.5/2100.0 |",
            "| Other Aurora viewers on this card (count / in front) | 2/1 |",
            "| Card memory in use by all programs (MB) | 6100 |",
            "| Card memory in use by other programs (MB) | 3200 |",
            "| Web page plugins running (count / seconds since the newest and the oldest started) | 2/12/185 |",
        ] {
            assert!(body.contains(expected), "missing {expected:?} in\n{body}");
        }
        // One module list, each module once.
        assert_eq!(body.matches("aurora_viewer id=").count(), 1, "{body}");
        assert!(!body.contains("End of session"), "{body}");
        for private in ["Private", "secret", "region_name", "someone", "layers_note", "OLD_NOTE"] {
            assert!(!body.contains(private), "leaked {private}:\n{body}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #6984: an integrated GPU's memories have a row each, from the
    /// lines the watchdog writes; a discrete card's report stays as it was.
    #[test]
    fn an_integrated_gpus_memories_have_a_row_each() {
        let (dir, record) = session();
        let mut state = crate::crash::State {
            vram_used_mb: Some(956),
            vram_budget_mb: Some(8312),
            vram_dedicated_mb: Some((520, 512)),
            vram_shared_mb: Some((436, 7800)),
            vram_left_out_mb: Some((250, 243)),
            ..Default::default()
        };
        let body = |state: &crate::crash::State| {
            let mut alive = "tick=1500\nresponsive=1499\n".to_owned();
            state.lines(&mut alive);
            std::fs::write(dir.join("alive.txt"), alive).unwrap();
            build_at(&record, &dir, None).body
        };
        let integrated = body(&state);
        assert!(
            integrated.contains(
                "| Video memory used / budget (MB) | 956/8312 |\n\
                 | Video memory set aside for the integrated GPU, used / budget (MB) | 520/512 |\n\
                 | Video memory the integrated GPU shares with the PC, used / budget (MB) | 436/7800 |\n\
                 | Video memory left out of the sum, used / budget (MB) | 250/243 |\n"
            ),
            "{integrated}"
        );
        // one heap for all
        state.vram_dedicated_mb = None;
        state.vram_left_out_mb = None;
        let unified = body(&state);
        assert!(
            unified.contains("the integrated GPU shares with the PC") && !unified.contains("set aside") && !unified.contains("left out"),
            "{unified}"
        );
        // a discrete card
        state.vram_shared_mb = None;
        let discrete = body(&state);
        assert!(discrete.contains("| Video memory used / budget (MB) | 956/8312 |"), "{discrete}");
        assert!(!discrete.contains("integrated GPU"), "{discrete}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_linux_session_end_names_no_windows_and_an_out_of_memory_kill() {
        let (dir, mut record) = session();
        record.os = "Linux (Pop!_OS 24.04) (7.2.15, x86_64)".into();
        std::fs::write(dir.join("alive.txt"), "tick=1500\nresponsive=1499\n").unwrap();
        let end = |body: &str| {
            body.lines()
                .find(|line| line.starts_with("| End of session |"))
                .unwrap_or_default()
                .to_owned()
        };
        // Kept words the crash triage groups by, and no Windows.
        let body = build_at(&record, &dir, None).body;
        assert_eq!(
            end(&body),
            "| End of session | not seen: the viewer and its watcher stopped together (process ended from outside, or the system stopped) |"
        );
        // The kernel's kill line: a fixed text, never the line's name, user or sizes.
        let line = "1765480000.123456 host kernel: Out of memory: Killed process 4242 (aurora-viewer) total-vm:40000000kB, anon-rss:30000000kB, file-rss:0kB, shmem-rss:0kB, UID:1000 pgtables:90000kB oom_score_adj:0";
        std::fs::write(dir.join(super::super::os_events::OOM_KILL), line).unwrap();
        let body = build_at(&record, &dir, None).body;
        assert_eq!(
            end(&body),
            "| End of session | seen in the kernel log: the out-of-memory killer ended the viewer |"
        );
        assert!(body.contains("| Session duration | 500 s (last sign of life) |"), "{body}");
        for private in ["4242", "total-vm", "UID:1000", "host kernel"] {
            assert!(!body.contains(private), "leaked {private}:\n{body}");
        }
        std::fs::write(
            dir.join(super::super::os_events::OOM_KILL),
            line.replace("Out of memory:", "Memory cgroup out of memory:"),
        )
        .unwrap();
        assert_eq!(
            end(&build_at(&record, &dir, None).body),
            "| End of session | seen in the kernel log: the out-of-memory killer ended the viewer at its memory limit (control group) |"
        );
        // A session that told its end keeps its own word.
        std::fs::write(dir.join("stopped-unix.txt"), "1510").unwrap();
        assert!(!build_at(&record, &dir, None).body.contains("End of session"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_windows_session_the_system_named_only_as_windows_keeps_its_windows_end() {
        let (dir, mut record) = session();
        // sysinfo named no version: `std::env::consts::OS`, in lower case.
        record.os = "windows (26200, x86_64)".into();
        std::fs::write(dir.join("alive.txt"), "tick=1500\nresponsive=1499\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains(
                "| End of session | not seen: the viewer and its watcher stopped together (process tree ended, or Windows stopped) |"
            ),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_its_watcher_did_not_see_end_uses_the_last_sign_of_life() {
        let (dir, record) = session();
        std::fs::write(dir.join("alive.txt"), "tick=1500\nresponsive=1499\n").unwrap();
        let body = build_at(&record, &dir, Some(1600)).body;
        assert!(body.contains("| Session duration | 500 s (last sign of life) |"), "{body}");
        assert!(
            body.contains("| End of session | not seen: Windows started again right after"),
            "{body}"
        );
        assert!(body.contains("| Window | answering until the end |"), "{body}");
        // Windows started long after: nothing says it went down with it.
        let body = build_at(&record, &dir, Some(90_000)).body;
        assert!(
            body.contains("| End of session | not seen: the viewer and its watcher stopped together"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_windows_ended_as_not_responding_names_its_exit_code() {
        let (dir, record) = session();
        std::fs::write(dir.join("exit-code.txt"), "0xCFFFFFFF").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        std::fs::write(dir.join("alive.txt"), "tick=1098\nresponsive=1098\nscreen=world\nfps=0.4\n").unwrap();
        let summary = build_at(&record, &dir, Some(10));
        assert_eq!(summary.title, "Crash: unexpected shutdown (0.7.1+3.gabcdef)");
        let body = &summary.body;
        for expected in [
            "| Crash | Unexpected shutdown |",
            "| Exit code | 0xCFFFFFFF (ended by Windows as not responding) |",
            "| Window | answering until the end |",
        ] {
            assert!(body.contains(expected), "missing {expected:?} in\n{body}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stall_names_the_render_threads_setup_in_it_in_plain_words_only() {
        let (dir, record) = session();
        let stall = |setup: Option<&str>| {
            std::fs::write(dir.join("gpu-stall.txt"), super::super::watchdog::stall_header(9, setup, false)).unwrap();
            build_at(&record, &dir, None).body
        };
        let body = stall(Some("7 s of it, DLSS's start still running"));
        assert!(
            body.contains("| GPU not responding | noticed after 9 s (how long the GPU hung is unknown), the window still answering; the render thread's setup: 7 s of it, DLSS's start still running |"),
            "{body}"
        );
        let body = stall(None);
        assert!(body.contains("the window still answering |") && !body.contains("setup:"), "{body}");
        // the session folder is local data: no markup reaches the summary
        let body = stall(Some("[x](https://example.com) | `y`"));
        assert!(body.contains("the window still answering |") && !body.contains("example"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_window_that_answered_again_just_before_windows_ended_it_tells_its_freeze() {
        // #5278's shape: the window answered again a second or so before
        // Windows ended the viewer as not responding.
        let (dir, record) = session();
        std::fs::write(dir.join("exit-code.txt"), "0xCFFFFFFF").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1099\nresponsive=1099\nanswered_at=1099\nanswered_after_s=12\nscreen=world\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Crash | Unexpected shutdown |"), "{body}");
        assert!(body.contains("| Exit code | 0xCFFFFFFF"), "{body}");
        assert!(
            body.contains("| Window | answering again 1 s before the end, after not answering for about 12 s |"),
            "{body}"
        );
        // The watchdog's keys are no rows of their own.
        assert!(!body.contains("answered_at") && !body.contains("answered_after_s"), "{body}");
        // no stacks were kept: no stack section
        assert!(!body.contains("### Stack"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_window_ended_just_after_answering_again_shows_what_held_it() {
        // #5718's shape, with the freeze's stacks kept when the window
        // answered again
        let (dir, record) = session();
        std::fs::write(dir.join("exit-code.txt"), "0xCFFFFFFF").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        let kept = |id: u64| format!("Freeze number: {id}\n{FREEZE}");
        std::fs::write(dir.join(super::super::watchdog::FREEZE_ANSWERED), kept(2)).unwrap();
        let alive = |begun: u64, id: u64, answered_at: u64| {
            format!("tick=1099\nresponsive=1099\nfreezes={begun}\nanswered_freeze={id}\nanswered_at={answered_at}\nanswered_after_s=12\n")
        };
        std::fs::write(dir.join("alive.txt"), alive(2, 2, 1083)).unwrap();
        let summary = build_at(&record, &dir, None);
        let body = summary.body;
        // still an unexpected shutdown, grouped as one by the triage
        assert_eq!(summary.title, "Crash: unexpected shutdown (0.7.1+3.gabcdef)");
        assert!(body.contains("| Crash | Unexpected shutdown |"), "{body}");
        assert!(body.contains("| Window | answering again 17 s before the end"), "{body}");
        assert!(
            body.contains("### Stack\n\nAt the freeze the window came out of before the end (Window row): what held it.\n\n```text\n00 "),
            "{body}"
        );
        assert!(body.contains("### Stack (aurora-render thread)"), "{body}");
        // the freeze numbers are no rows of their own
        assert!(!body.contains("freezes") && !body.contains("answered_freeze"), "{body}");
        // stacks of another freeze than the one the Window row tells (an
        // earlier one left in place, or a later one `alive.txt` could not
        // tell yet), or with no number (an earlier version's time): not
        // shown
        for other in [kept(1), kept(3), FREEZE.to_owned(), format!("Answered at: 1083\n{FREEZE}")] {
            std::fs::write(dir.join(super::super::watchdog::FREEZE_ANSWERED), other).unwrap();
            let body = build_at(&record, &dir, None).body;
            assert!(body.contains("| Window | answering again 17 s before the end"), "{body}");
            assert!(!body.contains("### Stack"), "{body}");
        }
        // a later freeze began (and saved no stacks of its own): the stacks
        // of the one the Window row tells are not shown as its
        std::fs::write(dir.join(super::super::watchdog::FREEZE_ANSWERED), kept(2)).unwrap();
        std::fs::write(dir.join("alive.txt"), alive(3, 2, 1083)).unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Window | answering again 17 s before the end"), "{body}");
        assert!(!body.contains("### Stack"), "{body}");
        // `alive.txt` could not be replaced when the later freeze began (a
        // viewer ended before the rename, or the rename refused), and the
        // stacks could not be removed: its pending copy tells that freeze
        std::fs::write(dir.join("alive.txt"), alive(2, 2, 1083)).unwrap();
        std::fs::write(dir.join("alive.pending"), alive(3, 2, 1083)).unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Window | answering again 17 s before the end"), "{body}");
        assert!(!body.contains("### Stack"), "{body}");
        // an older pending copy left by an earlier refused rename tells
        // nothing new: the stacks show
        std::fs::write(dir.join("alive.pending"), alive(1, 1, 1050)).unwrap();
        assert!(build_at(&record, &dir, None).body.contains("At the freeze the window came out of"));
        std::fs::remove_file(dir.join("alive.pending")).unwrap();
        // an older viewer's `alive.txt`, with no numbers: none shown
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1099\nresponsive=1099\nanswered_at=1083\nanswered_after_s=12\n",
        )
        .unwrap();
        assert!(!build_at(&record, &dir, None).body.contains("### Stack"));
        // a freeze the window came out of long before the end is past
        // history: its stacks are not shown
        std::fs::write(dir.join("alive.txt"), alive(2, 2, 1030)).unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Window | answering until the end |"), "{body}");
        assert!(!body.contains("### Stack"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6627: two freezes the window came out of in the same
    /// second (the clock stepped back between them) share their
    /// `answered_at`; the numbers still tell their stacks apart.
    #[test]
    fn two_freezes_answered_in_the_same_second_are_told_apart() {
        let (dir, record) = session();
        std::fs::write(dir.join("exit-code.txt"), "0xCFFFFFFF").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        // freeze 1's stacks left in place (their removal failed), freeze 2
        // answered in the same second with none of its own
        std::fs::write(
            dir.join(super::super::watchdog::FREEZE_ANSWERED),
            format!("Freeze number: 1\n{FREEZE}"),
        )
        .unwrap();
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1099\nresponsive=1099\nfreezes=2\nanswered_freeze=2\nanswered_at=1083\nanswered_after_s=6\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Window | answering again 17 s before the end"), "{body}");
        assert!(!body.contains("### Stack"), "{body}");
        // freeze 2's own stacks, same second: shown
        std::fs::write(
            dir.join(super::super::watchdog::FREEZE_ANSWERED),
            format!("Freeze number: 2\n{FREEZE}"),
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("At the freeze the window came out of before the end"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_freeze_at_the_end_shows_its_own_stacks_not_an_older_answered_ones() {
        let (dir, record) = session();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        std::fs::write(dir.join("freeze.txt"), FREEZE).unwrap();
        std::fs::write(
            dir.join(super::super::watchdog::FREEZE_ANSWERED),
            format!(
                "Freeze number: 1\n{}",
                FREEZE.replace("aurora_viewer+0x5000", "aurora_viewer+0x9999")
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1094\nresponsive=1090\nfreezes=2\nanswered_freeze=1\nanswered_at=1080\nanswered_after_s=7\n",
        )
        .unwrap();
        let summary = build_at(&record, &dir, None);
        assert_eq!(summary.title, "Crash: freeze (0.7.1+3.gabcdef)");
        assert!(!summary.body.contains("came out of"), "{}", summary.body);
        assert!(summary.body.contains("aurora_viewer+0x5000"), "{}", summary.body);
        assert!(!summary.body.contains("0x9999"), "{}", summary.body);
        // a freeze at the end whose stacks could not be read: its header
        // alone, and still no older freeze's stacks
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 9 s\nThread: main\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(!body.contains("came out of") && !body.contains("0x9999"), "{body}");
        // nor under a GPU stall with no stack, even when their number is the
        // Window row's
        std::fs::remove_file(dir.join("freeze.txt")).unwrap();
        std::fs::write(
            dir.join(super::super::watchdog::FREEZE_ANSWERED),
            format!(
                "Freeze number: 1\n{}",
                FREEZE.replace("aurora_viewer+0x5000", "aurora_viewer+0x9999")
            ),
        )
        .unwrap();
        std::fs::write(dir.join("gpu-stall.txt"), "GPU stall: no frame for 8 s\n").unwrap();
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1099\nresponsive=1099\nfreezes=1\nanswered_freeze=1\nanswered_at=1090\nanswered_after_s=7\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Window | answering again"), "{body}");
        assert!(!body.contains("came out of") && !body.contains("0x9999"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_start_that_never_showed_its_window_says_where_it_stood() {
        let (dir, record) = session();
        std::fs::write(dir.join("exit-code.txt"), "0x00000001").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        std::fs::write(dir.join("alive.txt"), "tick=1099\nstart_step=pipelines\nstart_pipelines=37/140\n").unwrap();
        std::fs::write(
            dir.join(super::super::watchdog::START_STACKS),
            FREEZE.replace("Freeze: no answer for 20 s", "Start: no window after 95 s"),
        )
        .unwrap();
        let summary = build_at(&record, &dir, None);
        let body = summary.body;
        // still an unexpected shutdown with its window never shown, as the
        // triage groups it
        assert_eq!(summary.title, "Crash: unexpected shutdown (0.7.1+3.gabcdef)");
        assert!(
            body.contains("| Window | never shown |\n| Startup step | making the render pipelines (37 of about 140) |"),
            "{body}"
        );
        assert!(
            body.contains("### Stack\n\nWhere the start stood, the window never shown (Startup step row).\n\n```text\n00 "),
            "{body}"
        );
        assert!(body.contains("### Stack (aurora-render thread)"), "{body}");
        // the watchdog's keys are no rows of their own
        assert!(!body.contains("start_step") && !body.contains("start_pipelines"), "{body}");
        // a window shown and frozen from its first frame: its freeze's
        // stacks, even with none read, never the start's
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 9 s\nThread: main\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(!body.contains("Where the start stood"), "{body}");
        std::fs::remove_file(dir.join("freeze.txt")).unwrap();
        // a window that was shown: no step and no start stacks, whatever
        // file a stopped removal left
        std::fs::write(dir.join("alive.txt"), "tick=1099\nresponsive=1099\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(!body.contains("Startup step") && !body.contains("### Stack"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_start_that_never_showed_its_window_publishes_its_walk() {
        let (dir, record) = session();
        std::fs::write(dir.join("exit-code.txt"), "0x00000001").unwrap();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        std::fs::write(dir.join("alive.txt"), "tick=1099\nstart_step=starting\n").unwrap();
        let start = FREEZE
            .replace("Freeze: no answer for 20 s", "Start: no window after 95 s")
            .replacen("\nThread: aurora-render\n", "\nStack walk: finished\nThread: aurora-render\n", 1);
        std::fs::write(dir.join(super::super::watchdog::START_STACKS), start).unwrap();
        let body = build_at(&record, &dir, None).body;
        std::fs::remove_dir_all(dir).unwrap();
        assert!(body.contains("Where the start stood"), "{body}");
        assert!(body.contains("| Stack walk | finished |\n"), "{body}");
    }

    #[test]
    fn the_startup_step_takes_only_the_watchdogs_words() {
        assert_eq!(start_step(Some("starting"), Some("0/140")).as_deref(), Some("before the renderer"));
        assert_eq!(start_step(Some("gpu-device"), None).as_deref(), Some("opening the graphics card"));
        assert_eq!(
            start_step(Some("pipelines"), Some("12/150")).as_deref(),
            Some("making the render pipelines (12 of about 150)")
        );
        assert_eq!(
            start_step(Some("pipelines"), Some("12/x")).as_deref(),
            Some("making the render pipelines")
        );
        assert_eq!(
            start_step(Some("ready"), Some("141/141")).as_deref(),
            Some("renderer ready, no frame shown yet")
        );
        // a version without the note, or a value of another shape
        assert_eq!(start_step(None, Some("1/2")), None);
        assert_eq!(start_step(Some("C:\\Users\\someone"), None), None);
    }

    #[test]
    fn a_freeze_long_before_the_end_or_none_leaves_the_window_answering_until_the_end() {
        let (dir, record) = session();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        for alive in [
            // came out of it 61 s before the end: past history
            "tick=1099\nresponsive=1099\nanswered_at=1039\nanswered_after_s=8\n",
            // an `alive.txt` of a version without the keys
            "tick=1099\nresponsive=1099\n",
            // answered after the end: the clock stepped back in between
            "tick=1099\nresponsive=1099\nanswered_at=1101\nanswered_after_s=8\n",
        ] {
            std::fs::write(dir.join("alive.txt"), alive).unwrap();
            let body = build_at(&record, &dir, None).body;
            assert!(body.contains("| Window | answering until the end |"), "{alive}\n{body}");
        }
        // exactly at the limit, it is still told
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1099\nresponsive=1099\nanswered_at=1040\nanswered_after_s=8\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains("| Window | answering again 60 s before the end, after not answering for about 8 s |"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn without_the_watchers_end_the_last_sign_of_life_dates_a_late_freeze() {
        // Linux, or a watcher that stopped with the viewer: no `stopped-unix.txt`.
        let (dir, record) = session();
        for (alive, window) in [
            // ended within 5 s of answering: the recovery's note is the last
            (
                "tick=1099\nresponsive=1099\nanswered_at=1099\nanswered_after_s=8\n",
                "answering again 0 s before the end, after not answering for about 8 s",
            ),
            // the 5 s notes after it keep the freeze
            (
                "tick=1119\nresponsive=1119\nanswered_at=1099\nanswered_after_s=8\n",
                "answering again 20 s before the end, after not answering for about 8 s",
            ),
            // one key without the other tells nothing
            ("tick=1099\nresponsive=1099\nanswered_at=1099\n", "answering until the end"),
        ] {
            std::fs::write(dir.join("alive.txt"), alive).unwrap();
            let body = build_at(&record, &dir, None).body;
            assert!(body.contains(&format!("| Window | {window} |")), "{alive}\n{body}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_window_frozen_again_after_answering_is_not_answering_at_the_end() {
        let (dir, record) = session();
        std::fs::write(dir.join("stopped-unix.txt"), "1100").unwrap();
        std::fs::write(dir.join("freeze.txt"), FREEZE).unwrap();
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1094\nresponsive=1090\nanswered_at=1080\nanswered_after_s=7\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Window | not answering for the last 15 s |"), "{body}");
        assert!(!body.contains("answering again"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sign_of_life_emptied_by_a_stopped_system_still_dates_the_end() {
        let (dir, record) = session();
        // What a power cut leaves of a file renamed without a flush.
        let alive = dir.join("alive.txt");
        std::fs::write(&alive, [0u8; 300]).unwrap();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1500);
        std::fs::File::options()
            .append(true)
            .open(&alive)
            .unwrap()
            .set_modified(at)
            .unwrap();
        let body = build_at(&record, &dir, Some(1600)).body;
        assert!(body.contains("| Session duration | 500 s (last sign of life) |"), "{body}");
        assert!(
            body.contains("| End of session | not seen: Windows started again right after"),
            "{body}"
        );
        // The content is lost: nothing to say about the window.
        assert!(!body.contains("| Window |"), "{body}");
        // A session that ended before its first sign of life stays unknown.
        std::fs::remove_file(&alive).unwrap();
        let body = build_at(&record, &dir, Some(1600)).body;
        assert!(!body.contains("Session duration"), "{body}");
        assert!(
            body.contains("| End of session | not seen: the viewer and its watcher stopped together"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    const OOM: &str = "Out of memory: 64 bytes\nNative stack (modules):\n00: aurora_viewer+0x10\nModules:\naurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000\nOut of memory: 70368744177664 bytes\nNative stack (modules):\n00: aurora_viewer+0x1234\n01: aurora_viewer+0x5678\nModules:\naurora_viewer id=FEDCBA9876543210FEDCBA98765432101 code=6700000Ac5e0000\n";

    #[test]
    fn a_failed_allocation_names_the_crash_only_when_the_process_failed_fast() {
        let (dir, record) = session();
        std::fs::write(dir.join("oom.txt"), OOM).unwrap();
        std::fs::write(dir.join("exit-code.txt"), "0xC0000409").unwrap();
        let summary = build_at(&record, &dir, None);
        assert_eq!(summary.title, "Crash: out of memory (0.7.1+3.gabcdef)");
        // the last allocation that failed, with its own stack
        assert!(
            summary.body.contains("| Crash | Out of memory (70368744177664 bytes) |"),
            "{}",
            summary.body
        );
        assert!(
            summary.body.contains("00 aurora_viewer+0x1234\n01 aurora_viewer+0x5678\n"),
            "{}",
            summary.body
        );
        assert!(!summary.body.contains("Waited for that memory"), "{}", summary.body);
        // with the wait: its own counts, newer than the sign of life's
        std::fs::write(dir.join("alive.txt"), "tick=1098\nmemory_refused=3/3/40\n").unwrap();
        let waited = OOM.replace(" bytes\n", " bytes\nWaited: 2003 ms, refused 12/11/2003\n");
        std::fs::write(dir.join("oom.txt"), waited).unwrap();
        let summary = build_at(&record, &dir, None);
        for line in [
            "| Crash | Out of memory (70368744177664 bytes) |\n| Waited for that memory (ms) | 2003 |",
            "| Memory requests the system refused (count / given after a wait / longest wait in ms) | 12/11/2003 |",
            "00 aurora_viewer+0x1234\n01 aurora_viewer+0x5678\n",
        ] {
            assert!(summary.body.contains(line), "{line}: {}", summary.body);
        }
        // more refused since, that one handled: the sign of life's are newer
        std::fs::write(dir.join("alive.txt"), "tick=1098\nmemory_refused=15/13/2003\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("longest wait in ms) | 15/13/2003 |"), "{body}");
        // as many refused, one given since
        std::fs::write(dir.join("alive.txt"), "tick=1098\nmemory_refused=12/12/2003\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("longest wait in ms) | 12/12/2003 |"), "{body}");
        std::fs::write(dir.join("alive.txt"), "tick=1098\nmemory_refused=3/3/40\n").unwrap();
        // handled, and a panic ended the session later: nothing of it is told
        std::fs::write(dir.join("panic.txt"), "Rust panic: panicked at src/a.rs:1:1:\nboom\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(!body.contains("Waited for that memory") && body.contains("| 3/3/40 |"), "{body}");
        std::fs::remove_file(dir.join("panic.txt")).unwrap();
        // handled (the process went on and ended another way): not the cause
        std::fs::write(dir.join("exit-code.txt"), "0xC0000005").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            !body.contains("Out of memory (") && !body.contains("Waited for that memory"),
            "{body}"
        );
        assert!(body.contains("longest wait in ms) | 3/3/40 |"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_closed_after_the_device_loss_says_so() {
        let (dir, record) = session();
        std::fs::write(dir.join("gpu-lost.txt"), []).unwrap();
        let summary = build_at(&record, &dir, None);
        assert_eq!(summary.title, "Crash: GPU device lost (0.7.1+3.gabcdef)");
        assert!(summary.body.contains("| Crash | GPU device lost |"), "{}", summary.body);
        // a render thread that panicked on the loss keeps its panic
        std::fs::write(
            dir.join("panic.txt"),
            "Rust panic: panicked at wgpu-30.0.1/src/backend/wgpu_core.rs:349:9:\nError in Device::poll\n",
        )
        .unwrap();
        assert!(build_at(&record, &dir, None).body.contains("| Crash | Rust panic |"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_overlay_hooks_of_the_session_are_named_from_the_fixed_list_only() {
        let (dir, record) = session();
        // no hook seen: no row
        assert!(!build_at(&record, &dir, None).body.contains("| Overlay hooks"));
        std::fs::write(
            dir.join("overlay-hooks.txt"),
            "DiscordHook64.dll\nC:\\Users\\Private Name\\evil.dll\nRTSSHooks64.dll\nDiscordHook64.dll\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains(
                "| Overlay hooks | Discord (in-game overlay or Go Live capture), DiscordHook64.dll; \
                 RivaTuner Statistics Server (MSI Afterburner's on-screen display), RTSSHooks64.dll |"
            ),
            "{body}"
        );
        assert!(!body.contains("Private") && !body.contains("evil"), "{body}");
        // a cell of the table: no hook may break it
        assert!(
            crate::overlay_hooks::KNOWN
                .iter()
                .all(|h| !h.program.contains('|') && !h.file.contains('|'))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_ended_on_a_loss_after_safe_graphics_names_the_state_at_the_first_loss() {
        let (dir, record) = session();
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        // the last state is the recovery's: the safe graphics after a second loss
        std::fs::write(
            dir.join("alive.txt"),
            "tick=1098\nscreen=world\npreset=potato\neffects=scale100,draw64\nsession_s=900\nloss_cause=device-lost\nweb_pages=0\n",
        )
        .unwrap();
        // the loss that began the run, on the graphics the user chose
        std::fs::write(
            dir.join(super::super::STATE_AT_LOSS),
            "screen=world\npreset=high\neffects=shadows3,contact-shadows,scale100,draw192\nsession_s=600\nweb_pages=1/181/181\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Graphics preset | potato |"), "{body}");
        let at_loss = body.split("### State at the GPU loss").nth(1).expect("the section");
        assert!(at_loss.contains("| Graphics preset | high |"), "{body}");
        assert!(
            at_loss.contains("| Effects on (graphics switches) | shadows3,contact-shadows,scale100,draw192 |"),
            "{body}"
        );
        // the web page that had started 181 s before the loss, ended since
        let web = "| Web page plugins running (count / seconds since the newest and the oldest started) |";
        assert!(body.contains(&format!("{web} 0 |")), "{body}");
        assert!(at_loss.contains(&format!("{web} 1/181/181 |")), "{body}");
        // only what differs: the screen was the same
        assert!(!at_loss.contains("| Screen |"), "{body}");
        let risk = body.lines().find(|l| l.starts_with("| Risk factors |")).expect("risk row");
        assert!(risk.contains("contact shadows") && risk.contains("high preset"), "{risk}");
        assert!(!risk.contains("potato"), "{risk}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_viewer_closed_before_its_last_state_named_the_loss_still_reports_the_state_at_it() {
        let (dir, record) = session();
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        // closed before the next 5 s note: the recovery's state, no loss fields
        std::fs::write(dir.join("alive.txt"), "tick=1098\nscreen=world\npreset=potato\n").unwrap();
        std::fs::write(
            dir.join(super::super::STATE_AT_LOSS),
            "screen=world\npreset=high\nloss_cause=other\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        let at_loss = body.split("### State at the GPU loss").nth(1).expect("the section");
        assert!(at_loss.contains("| Graphics preset | high |"), "{body}");
        assert!(at_loss.contains("unexpected Vulkan result (code not kept by wgpu-hal)"), "{body}");
        assert!(!at_loss.contains("| other |"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_that_did_not_end_on_a_loss_keeps_its_own_last_state() {
        let (dir, record) = session();
        // ended on a GPU stall, not a loss: Risk factors are still given
        std::fs::write(dir.join("gpu-stall.txt"), "").unwrap();
        // a loss recovered long before: no loss fields in the last state
        std::fs::write(dir.join("alive.txt"), "tick=1098\nscreen=world\npreset=low\neffects=scale100\n").unwrap();
        std::fs::write(
            dir.join(super::super::STATE_AT_LOSS),
            "screen=world\npreset=high\neffects=contact-shadows\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(!body.contains("### State at the GPU loss"), "{body}");
        let risk = body.lines().find(|l| l.starts_with("| Risk factors |")).expect("risk row");
        assert!(risk.contains("low preset") && !risk.contains("contact"), "{risk}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_gpu_loss_hook_snapshot_uses_only_known_module_names() {
        let (dir, record) = session();
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        std::fs::write(
            dir.join("overlay-hooks-loss.txt"),
            "DiscordHook64.dll\nC:\\Users\\Private\\evil.dll\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains("| Overlay hooks at GPU loss | Discord (in-game overlay or Go Live capture), DiscordHook64.dll |"),
            "{body}"
        );
        assert!(!body.contains("Private") && !body.contains("evil"), "{body}");
        // a snapshot with no known hook in it says so
        std::fs::write(dir.join("overlay-hooks-loss.txt"), "").unwrap();
        assert!(
            build_at(&record, &dir, None)
                .body
                .contains("| Overlay hooks at GPU loss | none loaded |")
        );
        // no snapshot (no loss, or not Windows): no row
        std::fs::remove_file(dir.join("overlay-hooks-loss.txt")).unwrap();
        assert!(!build_at(&record, &dir, None).body.contains("Overlay hooks at GPU loss"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_critical_thread_death_names_the_thread_with_the_panic() {
        let (dir, record) = session();
        std::fs::write(
            dir.join("panic.txt"),
            "Rust panic: panicked at crates/aurora-net/src/session.rs:10:5:\nboom\nNative stack (modules):\n00: aurora_viewer+0x1000\n",
        )
        .unwrap();
        std::fs::write(dir.join("thread.txt"), "aurora-net").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(body.contains("| Crash | Rust panic |"), "{body}");
        assert!(body.contains("| Thread | aurora-net (the session was ended) |"), "{body}");
        std::fs::write(dir.join("thread.txt"), "Private Name").unwrap();
        assert!(!build_at(&record, &dir, None).body.contains("| Thread |"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_crash_before_any_note_of_the_state_still_names_the_vulkan_layers() {
        let (dir, record) = session();
        std::fs::write(dir.join("vulkan-layers.txt"), "VK_LAYER_OBS_HOOK,VK_LAYER_RTSS\n").unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains("| Vulkan layers installed | VK_LAYER_OBS_HOOK,VK_LAYER_RTSS |"),
            "{body}"
        );
        assert!(!body.contains("### Last state"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_layers_file_that_is_not_all_layer_names_is_not_published() {
        assert_eq!(vulkan_layers(""), None);
        assert_eq!(vulkan_layers("VK_LAYER_OBS_HOOK,C:\\Users\\someone\\layer"), None);
        assert_eq!(vulkan_layers("VK_LAYER_OBS_HOOK,Alice Resident"), None);
        assert_eq!(vulkan_layers(&["VK_LAYER_OBS_HOOK"; 60].join(",")), None);
        assert_eq!(vulkan_layers(" VK_LAYER_NV_present\n").as_deref(), Some("VK_LAYER_NV_present"));
    }

    #[test]
    fn xr_runtime_rows_use_only_the_closed_runtime_vocabulary() {
        let log = "[t INFO aurora_render::xr_device] OpenXR runtime loaded: SteamVR\n[t INFO aurora_render::xr_device] OpenXR runtime created Vulkan device\n";
        assert_eq!(xr_runtime_in(log, "").as_deref(), Some("SteamVR, which created the Vulkan device"));
        assert_eq!(
            xr_runtime_in("[t INFO aurora_render::xr_device] OpenXR runtime loaded: /home/alice\n", ""),
            None
        );
    }

    #[test]
    fn the_openxr_layers_kept_out_are_named_only_beside_a_runtime() {
        let (dir, record) = session();
        let start = format!(
            "[t INFO  aurora_viewer] {}\n",
            crate::openxr_layers::log_line(crate::openxr_layers::CRASHING)
        );
        std::fs::write(dir.join("session.log"), &start).unwrap();
        assert!(!build_at(&record, &dir, None).body.contains("OpenXR layers kept out"));
        let runtime = "[t INFO  aurora_render::xr_device] OpenXR runtime loaded: SteamVR\n";
        std::fs::write(dir.join("session.log"), format!("{start}{runtime}")).unwrap();
        let body = build_at(&record, &dir, None).body;
        assert!(
            body.contains("| OpenXR layers kept out | XR_APILAYER_FREDEMMOTT_OpenKneeboard |"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// How a wgpu error begins in the log (aurora-render main_thread.rs).
    const WGPU_ERROR: &str = "[2026-11-04T10:00:00.000Z ERROR aurora_render::main_thread] wgpu error: ";

    #[test]
    fn gpu_errors_name_the_kind_and_operation_and_never_a_label() {
        let e = WGPU_ERROR;
        let log = format!(
            "[2026-11-04T09:59:00.000Z INFO  aurora_viewer] start\n\
             {e}Out of Memory\n\
             {e}Validation Error\n\nCaused by:\n  In Queue::write_buffer, label = 'Private Place'\n    In Device::nested\n      Buffer with 'Private Place' label is invalid\n\n\
             {e}Validation Error\n\nCaused by:\n  In Queue::write_buffer, label = 'Private Place'\n    Buffer is invalid\n (repeated 154 times in the last 10 s)\n\
             {e}Validation Error\n\nCaused by:\n  In CommandEncoder::finish\n    Encoder is invalid\n\n\
             [2026-11-04T10:00:01.000Z INFO  aurora_viewer] still here\n"
        );
        // a record that says "repeated 154 times" stands for 154 (#2311, x155)
        let expected = Some("out-of-memory (x1), Queue::write_buffer (x155), CommandEncoder::finish (x1)");
        assert_eq!(gpu_errors_in(&log, "").as_deref(), expected);
        // the head and the tail of a short log are the same text
        assert_eq!(gpu_errors_in(&log, &log).as_deref(), expected);
    }

    #[test]
    fn a_refusal_caught_by_an_error_scope_counts_like_the_others() {
        // the render targets refused at login (gpu_alloc.rs's scopes, #2887)
        let log = "[2026-11-04T10:00:00.000Z ERROR aurora_render::gpu_alloc] wgpu error: Out of Memory\n\nCaused by:\n  In Device::create_texture, label = 'hdr'\n    Not enough memory left.\n\
             [2026-11-04T10:00:00.000Z WARN  aurora_render::renderer] wgpu error: Out of Memory\n\
             [2026-11-04T10:00:01.000Z ERROR aurora_render::main_thread] wgpu error: Out of Memory\n\nCaused by:\n  In Device::create_texture, label = 'hdr'\n";
        assert_eq!(
            gpu_errors_in(log, "").as_deref(),
            Some("out-of-memory in Device::create_texture (x2)")
        );
    }

    /// The counts as aurora-render writes them: each error through its
    /// `LogThrottle`, in the text main_thread.rs's `error_text` gives (#2497).
    #[test]
    fn gpu_error_counts_follow_the_throttle_of_the_log() {
        use std::time::{Duration, Instant};
        // an out-of-memory ends with no newline, a validation error with one:
        // the repeat count ends a line of text, or is a line of its own
        let oom =
            "wgpu error: Out of Memory\n\nCaused by:\n  In Device::create_bind_group, label = 'Private Place'\n    Not enough memory left.";
        let validation =
            "wgpu error: Validation Error\n\nCaused by:\n  In Queue::write_buffer, label = 'Private Place'\n    Buffer is invalid\n";
        let mut throttle = aurora_render::gpu_alloc::LogThrottle::new(Duration::from_secs(10));
        let start = Instant::now();
        let mut log = String::new();
        // seven of each: six in the period, the last after it
        for second in [0u64, 1, 2, 3, 4, 5, 11] {
            for message in [oom, validation] {
                if let Some(line) = throttle.note(message, start + Duration::from_secs(second)) {
                    log.push_str(&format!(
                        "[2026-11-04T10:00:{second:02}.000Z ERROR aurora_render::main_thread] {line}\n"
                    ));
                }
            }
        }
        assert_eq!(log.matches("(repeated 6 times").count(), 2, "{log}");
        let expected = Some("out-of-memory in Device::create_bind_group (x7), Queue::write_buffer (x7)");
        assert_eq!(gpu_errors_in(&log, &log).as_deref(), expected);
        // the private file counts the same
        let ring = gpu_error_ring(&log, None);
        assert!(ring.iter().all(|entry| entry.contains(" count=7 ")), "{ring:?}");
    }

    /// A command buffer that recorded an invalid object, as wgpu 30 reports it
    /// on a device (an invalid texture copied from, an invalid bind group set
    /// in a pass, a destroyed buffer copied from): once at the encoder's
    /// finish, `In a CommandEncoder`, and once at the submit (#5550, #5659).
    #[test]
    fn a_refused_command_buffer_names_the_kind_of_object_never_its_label() {
        let e = WGPU_ERROR;
        let log = format!(
            "{e}Validation Error\n\nCaused by:\n  In a CommandEncoder, label = 'Private Place'\n    Texture with 'Private Place' label is invalid\n\n\
             {e}Validation Error\n\nCaused by:\n  In Queue::submit\n    Texture with 'Private Place' label is invalid\n (repeated 41 times in the last 10 s)\n\
             {e}Validation Error\n\nCaused by:\n  In a CommandEncoder\n    In a set_bind_group command\n      BindGroup with 'Private Place' label is invalid\n\n\
             {e}Validation Error\n\nCaused by:\n  In Queue::submit\n    In a set_bind_group command\n      BindGroup with 'Private Place' label is invalid\n\n\
             {e}Validation Error\n\nCaused by:\n  In Queue::submit\n    Buffer with 'Private Place' label has been destroyed\n\n\
             {e}Validation Error\n\nCaused by:\n  In Queue::submit\n    Private with 'Private Place' label is invalid\n\n"
        );
        assert_eq!(
            gpu_errors_in(&log, "").as_deref(),
            Some(
                "CommandEncoder::finish: invalid Texture (x1), Queue::submit: invalid Texture (x41), \
                 CommandEncoder::finish: invalid BindGroup (x1), Queue::submit: invalid BindGroup (x1), \
                 Queue::submit: destroyed Buffer (x1), Queue::submit (x1)"
            )
        );
        // the private file names them the same, its message keeps the label
        let ring = gpu_error_ring(&log, None);
        assert!(ring[0].contains(" operation=CommandEncoder::finish: invalid Texture "), "{ring:?}");
        assert!(ring[0].contains("'Private Place'"), "{ring:?}");
    }

    #[test]
    fn a_log_read_in_overlapping_head_and_tail_counts_each_error_once() {
        let records: Vec<String> = (0..4)
            .map(|i| {
                format!(
                    "{}Validation Error\n\nCaused by:\n  In Queue::submit\n    bad\n\n",
                    WGPU_ERROR.replace(":00.000Z", &format!(":0{i}.000Z"))
                )
            })
            .collect();
        // overlapping: records 1 and 2 in both
        assert_eq!(
            gpu_errors_in(&records[..3].concat(), &records[1..].concat()).as_deref(),
            Some("Queue::submit (x4)")
        );
        // apart, as in a log longer than both
        assert_eq!(
            gpu_errors_in(&records[..2].concat(), &records[2..].concat()).as_deref(),
            Some("Queue::submit (x4)")
        );
        // an error only in the head (the first ones of a long session) is kept
        assert_eq!(
            gpu_errors_in(&format!("{WGPU_ERROR}Out of Memory\n"), &records[3]).as_deref(),
            Some("out-of-memory (x1), Queue::submit (x1)")
        );
    }

    #[test]
    fn an_out_of_memory_error_says_which_call_when_the_log_does() {
        let e = WGPU_ERROR;
        let named = format!(
            "{e}Out of Memory\n\nCaused by:\n  In Device::create_bind_group, label = 'Private Place'\n    Not enough memory left.\n\
             [2026-11-04T10:00:01.000Z INFO  aurora_viewer] still here\n"
        );
        assert_eq!(
            gpu_errors_in(&named, &named).as_deref(),
            Some("out-of-memory in Device::create_bind_group (x1)")
        );
        // a name that is not an operation of wgpu's is not published
        let odd = format!("{e}Out of Memory\n\nCaused by:\n  In Alice::resident\n");
        assert_eq!(gpu_errors_in(&odd, "").as_deref(), Some("out-of-memory (x1)"));
        // a repeat record, as the throttle writes it: five more
        let repeated = format!(
            "{named}{e}Out of Memory\n\nCaused by:\n  In Device::create_bind_group, label = 'Private Place'\n    Not enough memory left. (repeated 5 times in the last 10 s)\n"
        );
        assert_eq!(
            gpu_errors_in(&repeated, "").as_deref(),
            Some("out-of-memory in Device::create_bind_group (x6)")
        );
        // a label that looks like a count is not one
        let odd = format!("{e}Validation Error\n\nCaused by:\n  In Queue::submit, label = '(repeated 9 times'\n    bad\n");
        assert_eq!(gpu_errors_in(&odd, "").as_deref(), Some("Queue::submit (x1)"));
        // the log of a build that wrote no sources, at its very end
        assert_eq!(
            gpu_errors_in(&format!("{e}Out of Memory\n"), "").as_deref(),
            Some("out-of-memory (x1)")
        );
    }

    #[test]
    fn a_gpu_error_of_another_shape_is_other_and_other_modules_are_left_out() {
        let e = WGPU_ERROR;
        for (log, expected) in [
            // no operation before the next record, or before the end
            (
                format!("{e}Validation Error\n\nCaused by:\n  Something else\n[t INFO  a] b\n"),
                Some("other (x1)"),
            ),
            (format!("{e}Validation Error\n"), Some("other (x1)")),
            // not an operation of wgpu's
            (
                format!("{e}Validation Error\n\nCaused by:\n  In Alice::resident\n"),
                Some("other (x1)"),
            ),
            (
                format!("{e}Validation Error\n\nCaused by:\n  In a render pass\n"),
                Some("other (x1)"),
            ),
            (
                format!("{e}Validation Error\n\nCaused by:\n  In Queue::Write Place\n"),
                Some("other (x1)"),
            ),
            // anything logged elsewhere could carry the marker
            (
                "[t INFO  aurora_viewer::chat] wgpu error: Out of Memory\n  In Queue::submit\n".to_owned(),
                None,
            ),
            ("  In Queue::submit\n".to_owned(), None),
        ] {
            assert_eq!(gpu_errors_in(&log, "").as_deref(), expected, "{log:?}");
        }
    }

    #[test]
    fn repeated_gpu_errors_are_counted_without_publishing_labels() {
        let log: String = ["a", "b", "c", "d", "e", "f", "g", "h"]
            .iter()
            .map(|m| format!("{WGPU_ERROR}Validation Error\n\nCaused by:\n  In Device::create_{m}\n"))
            .collect();
        let row = gpu_errors_in(&log, "").unwrap();
        assert_eq!(row.matches("Device::").count(), 8, "{row}");
        assert!(row.contains("Device::create_a (x1)"), "{row}");
        assert!(!row.contains("label"), "{row}");
        // ten at most, the first ones: the rest stays in the private file
        let log: String = (0..12)
            .map(|i| format!("{WGPU_ERROR}Validation Error\n\nCaused by:\n  In Device::create_{i}\n"))
            .collect();
        let row = gpu_errors_in(&log, "").unwrap();
        assert_eq!(row.matches("Device::").count(), 10, "{row}");
        assert!(row.starts_with("Device::create_0 (x1)") && row.ends_with(", …"), "{row}");
    }

    #[test]
    fn private_gpu_error_ring_deduplicates_caps_and_records_age_and_raw_label() {
        let stamp = "2026-11-04T10:00:00.000Z";
        let one = format!(
            "[{stamp} ERROR aurora_render::main_thread] wgpu error: Validation Error\n  In Queue::write_buffer, label = 'private label'\n"
        );
        let log = format!(
            "{one}[2026-11-04T10:00:05.000Z ERROR aurora_render::main_thread] wgpu error: Validation Error\n  In Queue::write_buffer, label = 'private label'\n(repeated 5 times in the last 10 s)\n"
        );
        let end = chrono::DateTime::parse_from_rfc3339(stamp).unwrap().timestamp() as u64 + 10;
        let ring = gpu_error_ring(&log, Some(end));
        assert_eq!(ring.len(), 1);
        // the first, then a record standing for 5
        assert!(ring[0].contains("operation=Queue::write_buffer count=6 age=5s"), "{}", ring[0]);
        assert!(ring[0].contains("private label"), "{}", ring[0]);

        let many = (0..55)
            .map(|i| format!("[{stamp} ERROR aurora_render::main_thread] wgpu error: Validation Error\n  In Device::create_{i}\n"))
            .collect::<String>();
        let capped = gpu_error_ring(&many, Some(end));
        assert_eq!(capped.len(), 50);
        assert!(!capped.iter().any(|entry| entry.contains("Device::create_0")));
    }

    #[test]
    fn risk_factors_are_ordered_by_weight_and_effect_labels_are_fixed() {
        let risk = risk_factors(
            Some("contact-shadows,ssr"),
            Some(123),
            Some(6),
            Some(4),
            Some("high"),
            Some("AMD driver 25.10".into()),
            true,
        );
        assert!(
            risk.starts_with("contact shadows · video-memory headroom 6% · SSR · overlay hook recorded"),
            "{risk}"
        );
        assert!(risk.contains("session 123s (not included:"), "{risk}");
        // a list, no rating: the weights are a guess, not a measure
        for rating in ["High", "Medium", "Low"] {
            assert!(!risk.contains(rating), "{risk}");
        }
        assert!(risk_factors(None, None, None, None, None, None, false).starts_with("none known"));
    }

    #[test]
    fn video_memory_headroom_is_computed_from_the_existing_state_sample() {
        assert_eq!(vram_headroom("940/1000"), Some(6));
        assert_eq!(vram_headroom("100/0"), None);
        assert_eq!(vram_headroom("100/x"), None);
    }

    #[test]
    fn driver_risk_label_keeps_only_known_vendor_and_numeric_version() {
        assert_eq!(
            driver_version("NVIDIA GeForce RTX 4070 (Vulkan, driver NVIDIA 581.57)", None),
            Some("NVIDIA driver 581.57".into())
        );
        assert_eq!(
            driver_version("AMD Radeon (Vulkan, driver Mesa 25.2.0 (private path))", None),
            Some("AMD driver 25.2.0".into())
        );
        // a distribution's suffix (#2482's report)
        assert_eq!(
            driver_version(
                "AMD Radeon RX 9070 XT (RADV GFX1201) (Vulkan, driver radv Mesa 26.2.5-arch3.1)",
                None
            ),
            Some("AMD driver 26.2.5".into())
        );
        assert_eq!(driver_version("Unknown hardware", None), None);
        // the GPU rows of real reports: AMD's Windows driver names itself a
        // driver before its version (#5209, #6169)
        assert_eq!(
            driver_version(
                "AMD Radeon(TM) Graphics (Vulkan, driver AMD proprietary driver 26.3.1 (AMD proprietary shader compiler), memory 0 MB dedicated + 1361 MB shared)",
                None
            ),
            Some("AMD driver 26.3.1".into())
        );
        assert_eq!(
            driver_version(
                "AMD Radeon RX 7600S (Vulkan, driver AMD proprietary driver 24.10.36.04 (LLPC), memory 8176 MB dedicated)",
                None
            ),
            Some("AMD driver 24.10.36.04".into())
        );
        // Intel's Windows driver gives no version: none, never the memory's 0 (#3240)
        assert_eq!(
            driver_version(
                "Intel(R) UHD Graphics (Vulkan, driver Intel Corporation Intel driver, memory 0 MB dedicated + 10130 MB shared)",
                None
            ),
            None
        );
        // Intel on Linux: Mesa's version
        assert_eq!(
            driver_version(
                "Intel(R) Iris(R) Xe Graphics (TGL GT2) (Vulkan, driver Intel open-source Mesa driver Mesa 25.2.4, memory 0 MB dedicated + 7820 MB shared)",
                None
            ),
            Some("Intel driver 25.2.4".into())
        );
        assert_eq!(
            driver_version(
                "NVIDIA GeForce RTX 3070 (Vulkan, driver NVIDIA 581.57, memory 8192 MB dedicated)",
                None
            ),
            Some("NVIDIA driver 581.57".into())
        );
        // Intel on Windows: the version the driver check read from the registry
        assert_eq!(
            driver_version(
                "Intel(R) UHD Graphics (Vulkan, driver Intel Corporation Intel driver, memory 0 MB dedicated + 10130 MB shared)",
                Some("31.0.101.5333")
            ),
            Some("Intel driver 31.0.101.5333".into())
        );
        // the Vulkan driver's own version first
        assert_eq!(
            driver_version(
                "NVIDIA GeForce RTX 3070 (Vulkan, driver NVIDIA 581.57, memory 8192 MB dedicated)",
                Some("32.0.15.8157")
            ),
            Some("NVIDIA driver 581.57".into())
        );
    }

    #[test]
    fn the_installed_driver_version_from_the_driver_check() {
        let log = "[t INFO  aurora_render::main_thread] GPU: Intel(R) UHD Graphics (Vulkan, driver Intel Corporation Intel driver, memory 0 MB dedicated + 10130 MB shared)\n\
                   [t INFO  aurora_viewer::app::driver_check] graphics driver: Intel Corporation Intel driver, installed 2024-03-12 as 31.0.101.5333: recent enough\n";
        assert_eq!(installed_driver_in(log), Some("31.0.101.5333"));
        let old = "[t WARN  aurora_viewer::app::driver_check] graphics driver: AMD proprietary driver 23.19.25.03 (AMD proprietary shader compiler), installed 2023-01-02 as 31.0.12029.1003: out of date, installed 47 months ago\n";
        assert_eq!(installed_driver_in(old), Some("31.0.12029.1003"));
        // Linux and macOS: no installed version
        assert_eq!(
            installed_driver_in("[t INFO  aurora_viewer::app::driver_check] graphics driver: radv Mesa 26.3.1-arch1.3: recent enough\n"),
            None
        );
        assert_eq!(installed_driver_in(""), None);
        // only digits and points are published, at most 24 of them
        let line = |version: &str| {
            format!("[t INFO  aurora_viewer::app::driver_check] graphics driver: x, installed 2024-03-12 as {version}: recent enough\n")
        };
        assert_eq!(installed_driver_in(&line("31.0.x")), None);
        assert_eq!(installed_driver_in(&line("...")), None);
        assert_eq!(installed_driver_in(&line(&"1.".repeat(13))), None);
    }

    #[test]
    fn a_gpu_loss_with_no_gpu_error_says_the_log_had_none() {
        let (dir, record) = session();
        std::fs::write(dir.join("alive.txt"), "tick=1098\nscreen=world\n").unwrap();
        // another crash: nothing to say, no row
        assert!(!build_at(&record, &dir, Some(10)).body.contains("| GPU errors |"));
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(body.contains("| GPU errors | none in the retained session log |"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_driver_fault_report_publishes_fixed_words_and_never_its_private_file() {
        let (dir, record) = session();
        std::fs::write(dir.join("alive.txt"), "tick=1098\nscreen=world\n").unwrap();
        // asked for, no loss: another crash shows no row
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 1 1 9 0 0 0 0\n").unwrap();
        assert!(!build_at(&record, &dir, Some(10)).body.contains("Driver fault report"));
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 1 1 6 2 1 10 1\n").unwrap();
        std::fs::write(
            dir.join("gpu-device-fault-private.txt"),
            "description: private-driver-text\naddress: WRITE_INVALID 0x12345678\n",
        )
        .unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(
            body.contains("| Driver fault report | read: 2 addresses (write-invalid, instruction pointer), 1 vendor record |"),
            "{body}"
        );
        assert!(!body.contains("private-driver-text") && !body.contains("0x12345678"), "{body}");
        // a file that is not the numbers gives no row
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 private-driver-text\n").unwrap();
        assert!(!build_at(&record, &dir, Some(10)).body.contains("Driver fault report"));
        // not offered, and the device lost: said so
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 0 0 0 0 0 0 0\n").unwrap();
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(body.contains("| Driver fault report | not offered by the driver |"), "{body}");
        // asked for, its write at the loss failed: never "no loss" beside one
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 1 1 9 0 0 0 0\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(
            body.contains("| Driver fault report | asked for; not saved at the loss |"),
            "{body}"
        );
        // not asked for, lost, the loss line out of the tail and no
        // gpu-lost.txt: the report's own flag keeps the row
        std::fs::remove_file(dir.join("gpu-lost.txt")).unwrap();
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 1 0 1 0 0 0 1\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(
            body.contains("| Driver fault report | offered by the driver, not asked for |"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_gpu_pass_row_is_there_only_with_the_markers_on_and_a_loss() {
        let (dir, record) = session();
        std::fs::write(dir.join("alive.txt"), "tick=1098\nscreen=world\n").unwrap();
        // on, no loss: another crash shows neither row
        std::fs::write(dir.join(super::super::GPU_FAULT), "f2 1 1 9 0 0 0 0 3 0\n").unwrap();
        assert!(!build_at(&record, &dir, Some(10)).body.contains("GPU pass at the first loss"));
        // read after a loss: the pass and its token
        std::fs::write(dir.join(super::super::GPU_FAULT), "f2 1 1 3 0 0 0 1 8 6\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(
            body.contains("| GPU pass at the first loss | the ray-traced passes [ray-traced] |"),
            "{body}"
        );
        // the markers alone, the fault report not offered
        std::fs::write(dir.join(super::super::GPU_FAULT), "f2 0 0 0 0 0 0 1 9 0\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(body.contains("| Driver fault report | not offered by the driver |"), "{body}");
        assert!(
            body.contains(
                "| GPU pass at the first loss | after the frame's last pass, or at the next frame's start (the markers cannot tell which) |"
            ),
            "{body}"
        );
        // off (the version before the markers too): no row, even at a loss
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 1 1 3 0 0 0 1\n").unwrap();
        assert!(!build_at(&record, &dir, Some(10)).body.contains("GPU pass at the first loss"));
        // on, its write at the loss failed: never "no loss" beside one
        std::fs::write(dir.join(super::super::GPU_FAULT), "f2 1 1 9 0 0 0 0 3 0\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(
            body.contains("| GPU pass at the first loss | on; not saved at the loss |"),
            "{body}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_later_loss_has_a_gpu_pass_row_of_its_own() {
        let (dir, record) = session();
        std::fs::write(dir.join("alive.txt"), "tick=1098\nscreen=world\n").unwrap();
        std::fs::write(dir.join("gpu-lost.txt"), "").unwrap();
        // off at the first loss, on by itself at the second
        std::fs::write(dir.join(super::super::GPU_FAULT), "f1 1 1 3 0 0 0 1\n").unwrap();
        assert!(!build_at(&record, &dir, Some(10)).body.contains("GPU pass at a later loss"));
        std::fs::write(dir.join(super::super::GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(!body.contains("GPU pass at the first loss"), "{body}");
        assert!(
            body.contains("| GPU pass at a later loss | loss 2: the ray-traced passes [ray-traced] |"),
            "{body}"
        );
        // on at both: both rows
        std::fs::write(dir.join(super::super::GPU_FAULT), "f2 1 1 3 0 0 0 1 8 1\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(
            body.contains("| GPU pass at the first loss | the shadow maps [shadows] |"),
            "{body}"
        );
        assert!(body.contains("| GPU pass at a later loss | loss 2: "), "{body}");
        // a changed file publishes nothing of its own
        std::fs::write(dir.join(super::super::GPU_FAULT_LATER), "l1 2 private-text 6\n").unwrap();
        assert!(!build_at(&record, &dir, Some(10)).body.contains("GPU pass at a later loss"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_numbers_and_fixed_names_of_the_state_are_published() {
        for (value, published) in [
            ("world", true),
            ("58.3", true),
            ("1920x1080", true),
            ("3120/5800", true),
            ("custom", true),
            ("Alice Resident", false),
            ("12/x", false),
            ("", false),
            ("1234567890123", false),
        ] {
            assert_eq!(state_value(value).is_some(), published, "{value:?}");
        }
    }

    #[test]
    fn unexpected_device_loss_has_human_wording_but_keeps_the_saved_key() {
        let (dir, record) = session();
        std::fs::write(dir.join("alive.txt"), "tick=1098\nloss_cause=other\n").unwrap();
        let body = build_at(&record, &dir, Some(10)).body;
        assert!(body.contains("unexpected Vulkan result (code not kept by wgpu-hal)"), "{body}");
        assert!(!body.contains("| GPU loss: what the message is about | other |"), "{body}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
