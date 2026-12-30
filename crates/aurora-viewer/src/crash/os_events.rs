//! Best-effort OS GPU-reset records collected for a stopped session, and on
//! Linux the kernel's out-of-memory kill of the viewer. Raw kernel lines
//! remain in the private crash folder; public reports use only a fixed
//! status, a count and a fixed end of session.

#[cfg(any(target_os = "linux", windows, test))]
use std::io::Read;
use std::path::Path;
#[cfg(any(target_os = "linux", windows, test))]
use std::process::{Child, Command, Output, Stdio};
#[cfg(any(target_os = "linux", windows, test))]
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", windows))]
const COLLECTION_BUDGET: Duration = Duration::from_secs(2);
#[cfg(any(target_os = "linux", windows, test))]
const MAX_COMMAND_OUTPUT: u64 = 4 * 1024 * 1024;

/// The kernel's line for the out-of-memory kill of the session's process,
/// found among the same records (Linux only; private, like them).
pub const OOM_KILL: &str = "os-oom-kill.txt";

/// Keep one look-ahead record so an exactly full result differs from a
/// truncated one. The public status must disclose discarded evidence.
#[cfg(any(target_os = "linux", windows, test))]
fn bounded_records(records: impl IntoIterator<Item = String>) -> (Vec<String>, bool) {
    let mut records = records.into_iter();
    let kept = records.by_ref().take(60).collect();
    (kept, records.next().is_some())
}

#[cfg(any(target_os = "linux", windows, test))]
fn output_before(command: &mut Command, deadline: Instant) -> std::io::Result<Output> {
    if Instant::now() >= deadline {
        return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "OS diagnostics budget expired"));
    }
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    // no console window over the crash window for each query
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    let mut child = aurora_child::spawn(command)?;
    let stdout = child.stdout.take();
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    if let Err(error) = std::thread::Builder::new().name("aurora-os-read".into()).spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stdout) = stdout {
            let mut stdout = stdout.take(MAX_COMMAND_OUTPUT);
            let _ = stdout.read_to_end(&mut bytes);
        }
        let _ = sender.send(bytes);
    }) {
        stop_child(child);
        return Err(error);
    }
    let status = match wait_until(&mut child, deadline) {
        Ok(status) => status,
        Err(error) => {
            stop_child(child);
            return Err(error);
        }
    };
    // Even a successfully exited utility can leave an inherited pipe open.
    // The same budget covers reading; never join that potentially stuck reader.
    let stdout = receiver
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            std::sync::mpsc::RecvTimeoutError::Timeout => {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "OS diagnostics output timed out")
            }
            std::sync::mpsc::RecvTimeoutError::Disconnected => std::io::Error::other("OS diagnostics reader stopped"),
        })?;
    Ok(Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

/// Cleanup is best effort under resource exhaustion: never wait or panic on
/// the report thread, including when a new reaper thread cannot be created.
#[cfg(any(target_os = "linux", windows, test))]
fn stop_child(mut child: Child) {
    let _ = child.kill();
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    let _ = std::thread::Builder::new().name("aurora-os-reap".into()).spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(any(target_os = "linux", windows, test))]
fn wait_until(child: &mut Child, deadline: Instant) -> std::io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "OS diagnostics command timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(target_os = "linux")]
pub fn collect(dir: &Path, unix: Option<u64>, pid: u32, started: u64, _process_started: u64) {
    let Some(unix) = unix else {
        let _ = std::fs::write(dir.join("os-gpu-events.status"), "not collected: crash time unavailable");
        return;
    };
    let since = unix.saturating_sub(120);
    // A system started after the last sign of life: the session ran in an
    // earlier boot, and its lines end there. Read past it, the query's newest
    // 1,000 lines would be a later boot's start-up alone.
    let boot = sysinfo::System::boot_time();
    let restarted = (boot > unix).then_some(boot);
    let until = query_until(unix, restarted);
    let since_arg = format!("@{since}");
    let deadline = Instant::now() + COLLECTION_BUDGET;
    // The system may have started more than once since: the session's own
    // boot, by its id, keeps a boot in between out of the query too.
    let session_boot = restarted.and_then(|_| session_boot_id(unix, deadline));
    let query = |boot: Option<&str>, until: u64| {
        output_before(
            std::process::Command::new("journalctl")
                // The kernel's messages of the window, from the session's
                // boot when it is known: `-k` would keep the current boot
                // only, and a GPU hang often needed a reboot.
                .arg("_TRANSPORT=kernel")
                .args(boot.map(|id| format!("_BOOT_ID={id}")))
                .args([
                    "--lines=1000",
                    "--since",
                    &since_arg,
                    "--until",
                    &format!("@{until}"),
                    "--output=short-unix",
                    "--no-pager",
                ]),
            deadline,
        )
        .ok()
        .filter(|output| output.status.success())
    };
    let dated = |journal: &Option<std::process::Output>| {
        journal
            .as_ref()
            .is_some_and(|output| has_dated_line(&String::from_utf8_lossy(&output.stdout)))
    };
    let mut journal = query(session_boot.as_ref().map(|boot| boot.id.as_str()), until);
    // The kill search ends where the session's lines do.
    let mut kill_until = restarted;
    if let Some(end) = session_boot
        .as_ref()
        .filter(|_| !dated(&journal))
        .and_then(|boot| fallback_until(boot, since, until))
    {
        // A second query that fails keeps the first one's answer.
        if let Some(output) = query(None, end) {
            journal = Some(output);
            kill_until = Some(end);
        }
    }
    // dmesg too when the journal gave no kernel line: journalctl cannot start
    // (a system without systemd), or the user may not read the system's
    // journal, where it prints "-- No entries --" and exits 0. Never after a
    // restart: dmesg holds the current boot only, and its first second falls
    // inside a window that ends at that boot's start.
    let dmesg = (!dated(&journal) && restarted.is_none())
        .then(|| output_before(std::process::Command::new("dmesg").args(["--time-format=raw"]), deadline).ok())
        .flatten()
        .filter(|output| output.status.success());
    let capped;
    // The kill search starts with the session's process; the GPU records
    // keep the whole window.
    let (lines, records_capped) = if let Some(output) = dmesg {
        capped = output.stdout.len() >= MAX_COMMAND_OUTPUT as usize;
        let text = String::from_utf8_lossy(&output.stdout);
        note_oom_kill(
            dir,
            dmesg_in_window(&text, boot, dmesg_kill_start(since, started, unix), until),
            pid,
        );
        parse_dmesg(&text, boot, since, until)
    } else if let Some(output) = journal {
        capped = output.stdout.len() >= MAX_COMMAND_OUTPUT as usize || output.stdout.iter().filter(|&&byte| byte == b'\n').count() >= 1000;
        let text = String::from_utf8_lossy(&output.stdout);
        note_oom_kill(dir, in_session(&text, kill_search_start(since, started, unix), kill_until), pid);
        parse_journal(&text)
    } else {
        let _ = std::fs::write(dir.join("os-gpu-events.status"), public_status(None));
        return;
    };
    let status = kernel_status(&lines, capped || records_capped);
    if lines.is_empty() {
        let _ = std::fs::write(dir.join("os-gpu-events.status"), status);
    } else {
        let _ = std::fs::write(dir.join("os-gpu-events.txt"), lines.join("\n"));
        let _ = std::fs::write(
            dir.join("os-gpu-events.status"),
            format!("{status} near the last heartbeat (approximate)"),
        );
    }
}

#[cfg(target_os = "linux")]
fn public_status(records: Option<&[String]>) -> String {
    match records {
        None => "not collected: kernel journal access denied or unavailable".into(),
        Some([]) => "collected: no matching kernel GPU records".into(),
        Some(lines) => format!("collected: {} matching kernel records", lines.len()),
    }
}

#[cfg(target_os = "linux")]
fn kernel_status(records: &[String], capped: bool) -> String {
    if capped {
        format!(
            "collected (incomplete): {} matching kernel records; query or retained-record limit reached",
            records.len()
        )
    } else {
        public_status(Some(records))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn collect(_dir: &Path, _unix: Option<u64>, _pid: u32, _started: u64, _process_started: u64) {}

/// Windows' own records are read without the process: its watcher saw how
/// the viewer ended. Queries of their own give the records of the
/// session's end that `crash/windows_end.rs` reads: those of the process
/// `pid` created at `process_started` (a FILETIME; Application log), and,
/// when the watcher did not see the end and Windows started again right
/// after the last sign of life, how that boot ended (System log).
#[cfg(windows)]
pub fn collect(dir: &Path, unix: Option<u64>, pid: u32, _started: u64, process_started: u64) {
    let Some(unix) = unix else {
        let _ = std::fs::write(dir.join("os-gpu-events.status"), "not collected: crash time unavailable");
        return;
    };
    let since = unix.saturating_sub(120);
    let until = unix.saturating_add(300);
    let deadline = Instant::now() + COLLECTION_BUDGET;
    let mut events = Vec::new();
    let mut queried = 0u8;
    let mut capped = false;
    // A Windows start after the last sign of life, with no exit seen by the
    // watcher: the session's boot may have ended under it, and the next boot
    // recorded how (crash/windows_end.rs checks that it started right after).
    let restarted = super::windows_end::may_have_restarted(dir.join("stopped-unix.txt").exists(), super::native::boot_unix(), unix);
    let exe = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.file_name().map(|name| name.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "aurora-viewer.exe".to_owned());
    let mut end_records = Vec::new();
    // The window in the query itself: WER files every kind of problem as
    // 1001, and the newest 1000 of them alone can miss a crash some time ago.
    let query = event_query(since, until);
    for channel in ["System", "Application"] {
        let result = output_before(
            std::process::Command::new(system_tool("wevtutil.exe")).args([
                "qe",
                channel,
                &query,
                "/rd:true",
                "/f:xml",
                // One root element around the events: without it, two or
                // more events are not one XML document and none parse.
                "/e:Events",
                // a cap all the same; the parser keeps the window too
                "/c:1000",
            ]),
            deadline,
        );
        if let Ok(output) = result
            && output.status.success()
        {
            queried += 1;
            let xml = String::from_utf8_lossy(&output.stdout);
            capped |= output.stdout.len() >= MAX_COMMAND_OUTPUT as usize || windows_event_count(&xml) >= 1000;
            let (records, records_capped) = parse_windows_events(&xml, since, until);
            capped |= records_capped;
            events.extend(records);
        }
    }
    // The session's own Application Error, WER BEX and Application Hang
    // records: a query of their own, so that they never push the GPU
    // records out of the one above.
    let result = output_before(
        std::process::Command::new(system_tool("wevtutil.exe")).args([
            "qe",
            "Application",
            &end_query(since, until),
            "/rd:true",
            "/f:xml",
            "/e:Events",
            "/c:1000",
        ]),
        deadline,
    );
    if let Ok(output) = result
        && output.status.success()
    {
        let xml = String::from_utf8_lossy(&output.stdout);
        // the newest records only, when there are more
        let complete = output.stdout.len() < MAX_COMMAND_OUTPUT as usize && windows_event_count(&xml) < 1000;
        end_records.extend(super::windows_end::app_records(
            &xml,
            complete,
            pid,
            process_started,
            &exe,
            unix,
            (since, until),
        ));
    }
    // How the session's boot ended, when Windows started again: a query of
    // its own, the oldest records first from the last sign of life on, so
    // that the first start it gives is the next boot's, as long as that boot
    // may still be taken for the session's end and have its records.
    if restarted {
        let result = output_before(
            std::process::Command::new(system_tool("wevtutil.exe")).args([
                "qe",
                "System",
                &restart_query(unix, unix.saturating_add(super::windows_end::RESTART_SPAN)),
                "/rd:false",
                "/f:xml",
                "/e:Events",
                "/c:200",
            ]),
            deadline,
        );
        if let Ok(output) = result
            && output.status.success()
        {
            let xml = String::from_utf8_lossy(&output.stdout);
            end_records.extend(super::windows_end::restart_record(&xml, unix));
        }
    }
    if !end_records.is_empty() {
        let _ = std::fs::write(dir.join(super::windows_end::FILE), end_records.join("\n"));
    }
    let (events, records_capped) = bounded_records(events);
    capped |= records_capped;
    if !events.is_empty() {
        let _ = std::fs::write(dir.join("os-gpu-events.txt"), events.join("\n"));
    }
    let settings = windows_graphics_settings(deadline);
    if !settings.is_empty() {
        let _ = std::fs::write(dir.join("os-gpu-settings.txt"), settings.join("\n"));
    }
    let dumps = watchdog_dumps(since, until);
    if !dumps.is_empty() {
        let _ = std::fs::write(dir.join("os-gpu-dumps.txt"), dumps.join("\n"));
    }
    let status = windows_status(queried, events.len(), capped);
    let _ = std::fs::write(dir.join("os-gpu-events.status"), status);
}

/// The XPath of the GPU reset events between `since` and `until` (Unix
/// seconds): Display 4101 (a driver reset, System) and Windows Error
/// Reporting's 1001 (Application), which `parse_windows_events` narrows to
/// its LiveKernelEvent reports.
#[cfg(any(windows, test))]
fn event_query(since: u64, until: u64) -> String {
    format!(
        "/q:*[System[(EventID=4101 or EventID=1001) and TimeCreated[@SystemTime>='{}' and @SystemTime<='{}']]]",
        windows_time(since),
        windows_time(until)
    )
}

/// The XPath of the session's own end records between `since` and `until`
/// (Unix seconds): Application Error 1000, Windows Error Reporting's 1001
/// (its BEX reports) and Application Hang 1002, each of its own provider.
#[cfg(any(windows, test))]
fn end_query(since: u64, until: u64) -> String {
    format!(
        "/q:*[System[((Provider[@Name='Application Error'] and EventID=1000) or (Provider[@Name='Windows Error Reporting'] and EventID=1001) or (Provider[@Name='Application Hang'] and EventID=1002)) and TimeCreated[@SystemTime>='{}' and @SystemTime<='{}']]]",
        windows_time(since),
        windows_time(until)
    )
}

/// The XPath of the records that tell how a boot ended, between `since`
/// and `until` (Unix seconds): a boot's start and its shutdown
/// (Kernel-General 12 and 13), the
/// unclean-shutdown record (Kernel-Power 41) and WER's BugCheck record
/// (1001), each of its own provider.
#[cfg(any(windows, test))]
fn restart_query(since: u64, until: u64) -> String {
    format!(
        "/q:*[System[((Provider[@Name='Microsoft-Windows-Kernel-General'] and (EventID=12 or EventID=13)) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001)) and TimeCreated[@SystemTime>='{}' and @SystemTime<='{}']]]",
        windows_time(since),
        windows_time(until)
    )
}

#[cfg(any(windows, test))]
fn windows_time(unix: u64) -> String {
    chrono::DateTime::from_timestamp(unix.min(i64::MAX as u64) as i64, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// A tool of Windows' own, by its full path: a bare name is searched in the
/// viewer's folder before System32.
#[cfg(windows)]
fn system_tool(name: &str) -> std::path::PathBuf {
    windows_root().join("System32").join(name)
}

#[cfg(windows)]
fn windows_root() -> std::path::PathBuf {
    std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
}

#[cfg(any(windows, test))]
fn windows_status(queried: u8, events: usize, capped: bool) -> String {
    if queried == 0 {
        "not collected: Windows event log query unavailable or denied".to_owned()
    } else if capped {
        format!(
            "collected (incomplete): {events} Windows GPU reset events; query or retained-record limit reached{}",
            if queried == 1 {
                " and the other channel was unavailable"
            } else {
                ""
            }
        )
    } else if queried == 1 {
        format!("collected (partial): {events} Windows GPU reset events; one event channel unavailable")
    } else {
        format!("collected: {events} Windows GPU reset events in the time window")
    }
}

#[cfg(any(windows, test))]
fn windows_event_count(xml: &str) -> usize {
    roxmltree::Document::parse(xml).map_or(0, |document| {
        document.descendants().filter(|node| node.tag_name().name() == "Event").count()
    })
}

#[cfg(any(windows, test))]
fn parse_windows_events(xml: &str, since: u64, until: u64) -> (Vec<String>, bool) {
    let Ok(document) = roxmltree::Document::parse(xml) else {
        return (Vec::new(), false);
    };
    bounded_records(
        document
            .descendants()
            .filter(|node| node.tag_name().name() == "Event")
            .filter_map(|event| {
                let system = event.children().find(|node| node.tag_name().name() == "System")?;
                let id: u32 = system
                    .children()
                    .find(|node| node.tag_name().name() == "EventID")?
                    .text()?
                    .parse()
                    .ok()?;
                let provider = system
                    .children()
                    .find(|node| node.tag_name().name() == "Provider")?
                    .attribute("Name")?;
                let created = system
                    .children()
                    .find(|node| node.tag_name().name() == "TimeCreated")?
                    .attribute("SystemTime")?;
                let time = chrono::DateTime::parse_from_rfc3339(created).ok()?;
                let timestamp = time.timestamp();
                if timestamp < since as i64 || timestamp > until as i64 {
                    return None;
                }
                if id == 4101 && provider.eq_ignore_ascii_case("Display") {
                    return Some(format!("Display 4101 at {}", time.to_rfc3339()));
                }
                if id == 1001 && provider.to_ascii_lowercase().contains("error reporting") {
                    let mut data = event
                        .descendants()
                        .filter(|node| node.tag_name().name() == "Data")
                        .filter_map(|node| node.text());
                    // Windows Error Reporting files every kind of problem as
                    // 1001: only its LiveKernelEvent reports are GPU resets.
                    // The code is P1, after the event's name: the fields
                    // before it (the bucket) are numbers of their own.
                    data.find(|text| text.trim().eq_ignore_ascii_case("LiveKernelEvent"))?;
                    let code = data.find_map(live_kernel_code)?;
                    return Some(format!("LiveKernelEvent {code} at {}", time.to_rfc3339()));
                }
                None
            }),
    )
}

#[cfg(any(windows, test))]
fn live_kernel_code(text: &str) -> Option<&'static str> {
    match text.trim().strip_prefix("0x").unwrap_or(text.trim()).to_ascii_lowercase().as_str() {
        "141" => Some("141"),
        "117" => Some("117"),
        "1a8" => Some("1a8"),
        _ => None,
    }
}

#[cfg(windows)]
fn windows_graphics_settings(deadline: Instant) -> Vec<String> {
    let mut values = Vec::new();
    for (key, name) in [
        (r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "TdrDelay"),
        (r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "TdrDdiDelay"),
        (r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "TdrLevel"),
        (r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode"),
        (r"HKLM\SOFTWARE\Microsoft\Windows\Dwm", "OverlayTestMode"),
    ] {
        let output = output_before(
            std::process::Command::new(system_tool("reg.exe")).args(["query", key, "/v", name]),
            deadline,
        );
        if let Ok(output) = output
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let value = stdout.lines().find(|line| line.contains(name)).unwrap_or("").trim();
            if !value.is_empty() {
                values.push(format!("{name}: {value}"));
            }
        }
    }
    values
}

#[cfg(windows)]
fn watchdog_dumps(since: u64, until: u64) -> Vec<String> {
    std::fs::read_dir(windows_root().join("LiveKernelReports").join("WATCHDOG"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            if !entry
                .path()
                .extension()
                .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("dmp"))
            {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            let modified = metadata.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            if modified < since || modified > until {
                return None;
            }
            Some(format!("{} {modified}", entry.file_name().to_string_lossy()))
        })
        .take(60)
        .collect()
}

#[cfg(target_os = "linux")]
fn parse_journal(text: &str) -> (Vec<String>, bool) {
    bounded_records(
        text.lines()
            .filter(|line| gpu_kernel_line(line))
            .map(|line| line.chars().take(2048).collect()),
    )
}

#[cfg(target_os = "linux")]
fn parse_dmesg(text: &str, boot: u64, since: u64, until: u64) -> (Vec<String>, bool) {
    bounded_records(
        dmesg_in_window(text, boot, since, until)
            .filter(|line| line.split_once(']').is_some_and(|(_, message)| gpu_kernel_line(message)))
            .map(|line| line.chars().take(2048).collect()),
    )
}

/// The time of a `journalctl --output=short-unix` line, in whole seconds.
#[cfg(target_os = "linux")]
fn journal_unix(line: &str) -> Option<u64> {
    line.split(['.', ' ']).next()?.parse().ok()
}

/// The end of the kernel query: 300 s after the last sign of life, or the
/// start of the next boot when the system started again before that.
#[cfg(target_os = "linux")]
fn query_until(unix: u64, restarted: Option<u64>) -> u64 {
    let until = unix.saturating_add(300);
    restarted.map_or(until, |boot| until.min(boot))
}

/// Whether journalctl's output holds a kernel line, not only its
/// "-- No entries --".
#[cfg(target_os = "linux")]
fn has_dated_line(text: &str) -> bool {
    text.lines().any(|line| journal_unix(line).is_some())
}

/// The boot the session ran in, from the journal's list of boots
/// (`journalctl --list-boots --output=json`, systemd 251 and later). None
/// when the list or the current boot's id cannot be read: the query then
/// ends at the current boot.
#[cfg(target_os = "linux")]
fn session_boot_id(unix: u64, deadline: Instant) -> Option<SessionBoot> {
    let current = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    // Half a second at most: the kernel query needs the rest of the budget.
    let deadline = deadline.min(Instant::now() + Duration::from_millis(500));
    let output = output_before(
        std::process::Command::new("journalctl").args(["--list-boots", "--output=json", "--no-pager"]),
        deadline,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    session_boot(&String::from_utf8_lossy(&output.stdout), unix, &current)
}

/// A boot of the journal's list, picked as the session's.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq)]
struct SessionBoot {
    /// Its id: 32 hexadecimal digits.
    id: String,
    /// Its last entry, in Unix seconds, when the list gives one.
    last: Option<u64>,
    /// The start of the first other boot dated after the last sign of
    /// life, in Unix seconds: the session's lines end there.
    next: Option<u64>,
}

/// The last boot of the list that started at or before the last sign of
/// life (`first_entry` in microseconds), never the current one (`current`,
/// the kernel's `boot_id`, with dashes): a clock set right only after the
/// journal started can date the current boot's first entry before the
/// session's end. Its id is 32 hexadecimal digits; anything else is not
/// passed to the query.
#[cfg(target_os = "linux")]
fn session_boot(list: &str, unix: u64, current: &str) -> Option<SessionBoot> {
    let current: String = current.trim().chars().filter(|c| *c != '-').collect();
    let boots: Vec<serde_json::Value> = serde_json::from_str(list).ok()?;
    let boots: Vec<(u64, Option<u64>, &str)> = boots
        .iter()
        .filter_map(|boot| {
            let first = boot.get("first_entry")?.as_u64()? / 1_000_000;
            let last = boot
                .get("last_entry")
                .and_then(serde_json::Value::as_u64)
                .map(|last| last / 1_000_000);
            Some((first, last, boot.get("boot_id")?.as_str()?))
        })
        .filter(|(_, _, id)| !id.eq_ignore_ascii_case(&current))
        .collect();
    let (_, last, id) = boots
        .iter()
        .filter(|(first, _, _)| *first <= unix)
        .max_by_key(|(first, _, _)| *first)?;
    (id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| SessionBoot {
        id: (*id).to_owned(),
        last: *last,
        next: boots.iter().map(|(first, _, _)| *first).filter(|first| *first > unix).min(),
    })
}

/// When the session's boot gave no kernel line in the window, the end of
/// a query of every boot, or None to keep its own (empty) answer. A boot
/// whose journal ended before the window may be an older one: a clock
/// ahead at boot and set back during the session dates the session's boot
/// after its end. It may also be the session's own, quiet for its last two
/// minutes. Every boot then, ending where the next boot after the session
/// starts, so that a boot in between adds no line, and the session's quiet
/// boot gets none either; a quiet boot whose journal ran into the window
/// keeps its answer.
#[cfg(target_os = "linux")]
fn fallback_until(boot: &SessionBoot, since: u64, until: u64) -> Option<u64> {
    boot.last
        .is_none_or(|last| last < since)
        .then(|| boot.next.map_or(until, |next| until.min(next)))
}

/// Where the search for the session's kill starts: the session's start, or
/// its last sign of life `unix` when the start is later, a clock set back
/// during the session. The window opens 120 s before the last sign of life,
/// and the process's pid may have been another's before it started: a
/// process of an earlier session, or of the boot before a restart, whose
/// kill the session's start keeps out while the clock is right. Past a
/// clock set back, a kill of the same pid dated by a clock ahead, earlier
/// in the same boot or in an earlier boot the query reads, can fall after
/// the last sign of life: the search takes it then. The last sign of life
/// is never past the window's end.
#[cfg(target_os = "linux")]
fn kill_search_start(since: u64, started: u64, unix: u64) -> u64 {
    since.max(started.min(unix))
}

/// The `dmesg` kill search starts a second earlier: its date adds the
/// whole seconds since boot to the boot's whole second, up to two seconds
/// early, while the session's start and its last sign of life are whole
/// seconds of the clock itself. `dmesg` holds the current boot only.
#[cfg(target_os = "linux")]
fn dmesg_kill_start(since: u64, started: u64, unix: u64) -> u64 {
    kill_search_start(since, started, unix).saturating_sub(1)
}

/// The journal lines from `from` to the next boot: a kill line dated in
/// the next boot (the query ends on its whole second) is another process's.
#[cfg(target_os = "linux")]
fn in_session(text: &str, from: u64, restarted: Option<u64>) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(move |line| journal_unix(line).is_some_and(|time| time >= from && restarted.is_none_or(|boot| time < boot)))
}

/// The `dmesg --time-format=raw` lines dated inside the window.
#[cfg(target_os = "linux")]
fn dmesg_in_window(text: &str, boot: u64, since: u64, until: u64) -> impl Iterator<Item = &str> {
    text.lines().filter(move |line| {
        let Some((seconds, _)) = line.strip_prefix('[').and_then(|rest| rest.split_once(']')) else {
            return false;
        };
        let Ok(time) = seconds.trim().parse::<f64>() else {
            return false;
        };
        let unix = boot.saturating_add(time as u64);
        unix >= since && unix <= until
    })
}

/// Keeps the kernel's out-of-memory kill of the session's process, when one
/// is among the records. None found says nothing: the journal may be
/// unreadable, or its line beyond the query's limit.
#[cfg(target_os = "linux")]
fn note_oom_kill<'a>(dir: &Path, lines: impl IntoIterator<Item = &'a str>, pid: u32) {
    if let Some(line) = oom_kill_of(lines, pid) {
        let _ = std::fs::write(dir.join(OOM_KILL), line.chars().take(2048).collect::<String>());
    }
}

/// The kernel's report of the out-of-memory kill of process `pid`
/// (mm/oom_kill.c: "<reason>: Killed process <pid> (<name>) total-vm:…",
/// the reason "Out of memory", "Out of memory (oom_kill_allocating_task)" or
/// "Memory cgroup out of memory"). The pid, not the name: another viewer, or
/// another program, may be the one killed. The kernel names the process by
/// its first thread with memory, the main thread while the viewer runs.
#[cfg(target_os = "linux")]
fn oom_kill_of<'a>(lines: impl IntoIterator<Item = &'a str>, pid: u32) -> Option<&'a str> {
    lines.into_iter().find(|line| {
        line.split_once(": Killed process ").is_some_and(|(reason, rest)| {
            reason.to_ascii_lowercase().contains("out of memory")
                && rest.split(' ').next().and_then(|number| number.parse::<u32>().ok()) == Some(pid)
        })
    })
}

/// A kernel line of a GPU driver's: one that names it. "timeout", "reset"
/// or "fault" alone would take USB, disk and network lines too, and
/// "default"; the public row counts these lines as GPU records.
#[cfg(target_os = "linux")]
fn gpu_kernel_line(line: &str) -> bool {
    const TERMS: [&str; 5] = ["amdgpu", "radeon", "nouveau", "nvidia", "i915"];
    // Short terms only as whole words: "xe" is in "exec".
    const WORDS: [&str; 3] = ["xe", "drm", "gpu"];
    let lower = line.to_ascii_lowercase();
    TERMS.iter().any(|term| lower.contains(term)) || lower.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| WORDS.contains(&word))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn out_of_memory_kill_is_the_sessions_own_process_only() {
        let kill = |reason: &str, pid: u32| {
            format!(
                "1765480000.123456 host kernel: {reason}: Killed process {pid} (aurora-viewer) total-vm:40000000kB, anon-rss:30000000kB, file-rss:0kB, shmem-rss:0kB, UID:1000 pgtables:90000kB oom_score_adj:0"
            )
        };
        let global = kill("Out of memory", 4242);
        let journal = format!("noise\n{}\n{global}\n", kill("Out of memory", 42));
        assert_eq!(oom_kill_of(journal.lines(), 4242), Some(global.as_str()));
        // Another process killed in the window, its pid a prefix of ours or not.
        assert_eq!(oom_kill_of(journal.lines(), 424), None);
        assert_eq!(oom_kill_of(journal.lines(), 7), None);
        let cgroup = kill("Memory cgroup out of memory", 4242);
        assert_eq!(oom_kill_of([cgroup.as_str()], 4242), Some(cgroup.as_str()));
        let allocating = kill("Out of memory (oom_kill_allocating_task)", 4242);
        assert_eq!(oom_kill_of([allocating.as_str()], 4242), Some(allocating.as_str()));
        // Not a kill: a victim already exiting, a line of another subsystem.
        assert_eq!(
            oom_kill_of(
                ["kernel: Out of memory: OOM victim 4242 (aurora-viewer) is already exiting. Skip killing the task"],
                4242
            ),
            None
        );
        assert_eq!(oom_kill_of(["kernel: watchdog: Killed process 4242 (aurora-viewer)"], 4242), None);
        // The journal's time, which keeps a later boot's kill out.
        assert_eq!(journal_unix(&global), Some(1_765_480_000));
        assert_eq!(journal_unix("noise"), None);
    }

    #[test]
    fn a_restart_ends_the_query_and_keeps_the_next_boot_out() {
        assert_eq!(query_until(1_000, None), 1_300);
        assert_eq!(query_until(1_000, Some(1_060)), 1_060);
        assert_eq!(query_until(1_000, Some(5_000)), 1_300);
        let text = "1059.9 host kernel: Out of memory: Killed process 9 (x)\n\
                    1060.2 host kernel: Out of memory: Killed process 9 (y)\n\
                    not dated";
        assert_eq!(
            in_session(text, 0, Some(1_060)).collect::<Vec<_>>(),
            ["1059.9 host kernel: Out of memory: Killed process 9 (x)"]
        );
        assert_eq!(in_session(text, 0, None).count(), 2);
    }

    #[test]
    fn every_boot_only_when_the_picked_one_ended_before_the_window() {
        let boot = |last, next| SessionBoot {
            id: "a".repeat(32),
            last,
            next,
        };
        // The session's boot, quiet in the window: its own empty answer stands.
        assert_eq!(fallback_until(&boot(Some(1_200), Some(1_250)), 1_000, 1_300), None);
        assert_eq!(fallback_until(&boot(Some(1_000), None), 1_000, 1_300), None);
        // An older boot picked: every boot, up to the next one's start
        // (the session's own, dated late by its clock), never past the query's end.
        assert_eq!(fallback_until(&boot(Some(900), Some(1_250)), 1_000, 1_300), Some(1_250));
        assert_eq!(fallback_until(&boot(Some(900), Some(2_000)), 1_000, 1_300), Some(1_300));
        assert_eq!(fallback_until(&boot(None, None), 1_000, 1_300), Some(1_300));
    }

    #[test]
    fn the_session_boot_is_the_last_one_started_before_its_end() {
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        let list = format!(
            r#"[{{"index":-2,"boot_id":"{a}","first_entry":500000000,"last_entry":1000500000}},
                {{"index":-1,"boot_id":"{b}","first_entry":1060000000,"last_entry":1100000000}},
                {{"index":0,"boot_id":"{c}","first_entry":90000000000,"last_entry":90000000001}}]"#,
            c = "c".repeat(32)
        );
        let current = "cccccccc-cccc-cccc-cccc-cccccccccccc\n";
        let id = |boot: Option<SessionBoot>| boot.map(|boot| boot.id);
        // Two restarts since the last sign of life: the first boot is the session's.
        assert_eq!(
            session_boot(&list, 1_000, current),
            Some(SessionBoot {
                id: a.clone(),
                last: Some(1_000),
                next: Some(1_060)
            })
        );
        assert_eq!(
            session_boot(&list, 1_060, current),
            Some(SessionBoot {
                id: b.clone(),
                last: Some(1_100),
                next: None
            })
        );
        assert_eq!(session_boot(&list, 100, current), None);
        // The current boot dated before the end by a clock set late is never the session's.
        assert_eq!(id(session_boot(&list, 90_000_000, current)), Some(b));
        assert_eq!(id(session_boot(&list, 90_000_000, "dddd")), Some("c".repeat(32)));
        // systemd before 251 prints a table, not JSON; an id that is not one stays out.
        assert_eq!(
            session_boot("IDX BOOT ID FIRST ENTRY LAST ENTRY\n  0 5c2c Thu", 1_000, current),
            None
        );
        assert_eq!(session_boot(r#"[{"boot_id":"-n","first_entry":0}]"#, 1_000, current), None);
    }

    #[test]
    fn a_kill_before_the_session_started_is_another_process_with_its_pid() {
        // The kernel killed pid 4242 at 1_000; the session's process, pid
        // 4242 again, started at 1_050 and gave its last sign of life at
        // 1_100, so the window opens at 980.
        let before = "1000.5 host kernel: Out of memory: Killed process 4242 (aurora-viewer)";
        let after = "1090.5 host kernel: Out of memory: Killed process 4242 (aurora-viewer)";
        let journal = format!("{before}\n");
        assert_eq!(oom_kill_of(in_session(&journal, 1_050, None), 4242), None);
        assert_eq!(oom_kill_of(in_session(&journal, 1_050, Some(5_000)), 4242), None);
        let journal = format!("{before}\n{after}\n");
        assert_eq!(oom_kill_of(in_session(&journal, 1_050, None), 4242), Some(after));
        // A kill in the session's first second still counts.
        let first = "1050.0 host kernel: Out of memory: Killed process 4242 (aurora-viewer)";
        assert_eq!(oom_kill_of(in_session(first, 1_050, None), 4242), Some(first));
        assert_eq!(kill_search_start(980, 1_050, 1_100), 1_050);
        // dmesg, booted at 900: the same kills 100 s and 190 s after boot.
        let start = dmesg_kill_start(980, 1_050, 1_100);
        assert_eq!(start, 1_049);
        let dmesg = "[ 100.5] Out of memory: Killed process 4242 (aurora-viewer)\n";
        assert_eq!(oom_kill_of(dmesg_in_window(dmesg, 900, start, 1_400), 4242), None);
        let dmesg = "[ 100.5] Out of memory: Killed process 4242 (x)\n[ 190.5] Out of memory: Killed process 4242 (y)\n";
        assert_eq!(
            oom_kill_of(dmesg_in_window(dmesg, 900, start, 1_400), 4242),
            Some("[ 190.5] Out of memory: Killed process 4242 (y)")
        );
    }

    #[test]
    fn a_clock_set_back_during_the_session_keeps_its_kill() {
        // Started with the clock 4_000 s ahead (5_050), set back since: the
        // last sign of life (1_100) and the kill (1_100.5) carry the right
        // time. The search starts at the last sign of life, still after the
        // earlier process's kill (1_000.5).
        let start = kill_search_start(980, 5_050, 1_100);
        assert_eq!(start, 1_100);
        let before = "1000.5 host kernel: Out of memory: Killed process 4242 (aurora-viewer)";
        let kill = "1100.5 host kernel: Out of memory: Killed process 4242 (aurora-viewer)";
        let journal = format!("{before}\n{kill}\n");
        assert_eq!(oom_kill_of(in_session(&journal, start, None), 4242), Some(kill));
        // dmesg, booted at 900.9 (900 in whole seconds), the last sign of
        // life at 1_101.0: the kill 0.2 s later is 200.3 s after boot, dated
        // 1_100, and kept; the earlier process's kill is not.
        let start = dmesg_kill_start(980, 5_050, 1_101);
        let dmesg = "[ 100.5] Out of memory: Killed process 4242 (x)\n[ 200.3] Out of memory: Killed process 4242 (y)\n";
        assert_eq!(
            oom_kill_of(dmesg_in_window(dmesg, 900, start, 1_400), 4242),
            Some("[ 200.3] Out of memory: Killed process 4242 (y)")
        );
        assert_eq!(
            oom_kill_of(dmesg_in_window(dmesg, 900, kill_search_start(980, 5_050, 1_101), 1_400), 4242),
            None
        );
        // A record without a start (0) searches the whole window.
        assert_eq!(kill_search_start(980, 0, 1_100), 980);
        assert_eq!(dmesg_kill_start(980, 0, 1_100), 979);
    }

    #[test]
    fn an_empty_journal_is_not_a_read_one() {
        assert!(!has_dated_line("-- No entries --\n"));
        assert!(!has_dated_line(""));
        assert!(has_dated_line("-- No entries --\n1059.9 host kernel: x"));
    }

    #[test]
    fn dmesg_window_keeps_dated_lines_inside_it() {
        let text = "[  10.0] early\n[ 100.0] Out of memory: Killed process 9 (x)\n[ 900.0] late\nnot dated";
        assert_eq!(
            dmesg_in_window(text, 1_000, 1_090, 1_150).collect::<Vec<_>>(),
            ["[ 100.0] Out of memory: Killed process 9 (x)"]
        );
    }

    #[test]
    fn kernel_filter_takes_short_terms_as_whole_words_only() {
        assert!(gpu_kernel_line("xe 0000:03:00.0: [drm] GT0: hang"));
        assert!(gpu_kernel_line("[drm:amdgpu_job_timedout] ring gfx_0.0.0 timeout"));
        assert!(!gpu_kernel_line("audit: exec of /usr/bin/string during boot"));
        // the words of a GPU reset, from another driver: not counted
        assert!(!gpu_kernel_line("usb 1-4: reset high-speed USB device number 3 using xhci_hcd"));
        assert!(!gpu_kernel_line("nvme nvme0: I/O 12 QID 3 timeout, aborting"));
        assert!(!gpu_kernel_line("cfg80211: loading the default regulatory fault rules"));
    }

    #[test]
    fn journal_parser_filters_gpu_lines_and_caps_count_and_length() {
        let text = "noise\nkernel: amdgpu ring timeout\n";
        assert_eq!(parse_journal(text).0, ["kernel: amdgpu ring timeout"]);
        let many = (0..80).map(|n| format!("kernel: drm reset {n}")).collect::<Vec<_>>().join("\n");
        let (records, capped) = parse_journal(&many);
        assert_eq!(records.len(), 60);
        assert!(capped);
        assert!(kernel_status(&records, capped).starts_with("collected (incomplete):"));
        assert!(!parse_journal(&many.lines().take(60).collect::<Vec<_>>().join("\n")).1);
        assert!(parse_journal(&"x".repeat(4096)).0.is_empty());
        assert_eq!(parse_journal(&format!("kernel: nvidia {}", "x".repeat(3000))).0[0].len(), 2048);
    }

    #[test]
    fn unavailable_kernel_access_is_reported_separately_from_no_events() {
        assert!(public_status(None).starts_with("not collected:"));
        assert!(public_status(Some(&[])).starts_with("collected:"));
        assert!(kernel_status(&[], true).starts_with("collected (incomplete):"));
    }

    #[test]
    fn dmesg_fallback_uses_the_boot_time_and_requested_window() {
        let text = "[ 100.0] amdgpu: ring timeout\n[ 200.0] drm: reset\n[ 100.0] unrelated\n";
        assert_eq!(parse_dmesg(text, 1_000, 1_090, 1_150).0, ["[ 100.0] amdgpu: ring timeout"]);
    }
}

#[cfg(test)]
mod windows_parser_tests {
    #[test]
    fn windows_event_fixtures_keep_only_gpu_event_names_and_times_in_range() {
        let xml = r#"<Events xmlns="http://schemas.microsoft.com/win/2004/08/events/event">
          <Event><System><Provider Name="Display"/><EventID>4101</EventID><TimeCreated SystemTime="2026-11-04T10:00:00.000Z"/></System><EventData><Data>private event contents</Data></EventData></Event>
          <Event><System><Provider Name="Windows Error Reporting"/><EventID>1001</EventID><TimeCreated SystemTime="2026-11-04T10:00:01.000Z"/></System><EventData><Data>LiveKernelEvent</Data><Data>141</Data></EventData></Event>
          <Event><System><Provider Name="Display"/><EventID>4101</EventID><TimeCreated SystemTime="2026-11-04T12:00:00.000Z"/></System></Event>
        </Events>"#;
        let start = chrono::DateTime::parse_from_rfc3339("2026-11-04T09:59:00Z").unwrap().timestamp() as u64;
        let end = chrono::DateTime::parse_from_rfc3339("2026-11-04T10:05:00Z").unwrap().timestamp() as u64;
        let (events, capped) = super::parse_windows_events(xml, start, end);
        assert!(!capped);
        assert_eq!(events.len(), 2);
        assert!(events[0].starts_with("Display 4101 at 2026-11-04T10:00:00"));
        assert!(events[1].starts_with("LiveKernelEvent 141 at 2026-11-04T10:00:01"));
        assert!(events.iter().all(|event| !event.contains("private event contents")));
    }

    #[test]
    fn the_event_query_asks_for_the_window_only() {
        let since = chrono::DateTime::parse_from_rfc3339("2026-11-04T09:58:00Z").unwrap().timestamp() as u64;
        assert_eq!(
            super::event_query(since, since + 420),
            "/q:*[System[(EventID=4101 or EventID=1001) and TimeCreated[@SystemTime>='2026-11-04T09:58:00.000Z' and @SystemTime<='2026-11-04T10:05:00.000Z']]]"
        );
    }

    #[test]
    fn the_end_query_asks_for_each_record_of_its_own_provider() {
        let since = chrono::DateTime::parse_from_rfc3339("2026-11-04T09:58:00Z").unwrap().timestamp() as u64;
        assert_eq!(
            super::end_query(since, since + 60),
            "/q:*[System[((Provider[@Name='Application Error'] and EventID=1000) or (Provider[@Name='Windows Error Reporting'] and EventID=1001) or (Provider[@Name='Application Hang'] and EventID=1002)) and TimeCreated[@SystemTime>='2026-11-04T09:58:00.000Z' and @SystemTime<='2026-11-04T09:59:00.000Z']]]"
        );
    }

    #[test]
    fn the_restart_query_asks_for_each_record_of_its_own_provider() {
        let since = chrono::DateTime::parse_from_rfc3339("2026-11-04T09:58:00Z").unwrap().timestamp() as u64;
        assert_eq!(
            super::restart_query(since, since + 60),
            "/q:*[System[((Provider[@Name='Microsoft-Windows-Kernel-General'] and (EventID=12 or EventID=13)) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001)) and TimeCreated[@SystemTime>='2026-11-04T09:58:00.000Z' and @SystemTime<='2026-11-04T09:59:00.000Z']]]"
        );
    }

    #[test]
    fn a_live_kernel_event_code_is_read_after_the_event_name() {
        // a bucket that happens to read 141 is not the code
        let xml = r#"<Events><Event><System><Provider Name="Windows Error Reporting"/><EventID>1001</EventID><TimeCreated SystemTime="2026-11-04T10:00:01.000Z"/></System><EventData><Data>141</Data><Data>0</Data><Data>LiveKernelEvent</Data><Data>Not available</Data><Data>0</Data><Data>117</Data></EventData></Event></Events>"#;
        let (events, _) = super::parse_windows_events(xml, 0, i64::MAX as u64);
        assert_eq!(events.len(), 1);
        assert!(events[0].starts_with("LiveKernelEvent 117 at "), "{events:?}");
    }

    #[test]
    fn malformed_windows_event_xml_is_not_collected_as_a_record() {
        assert!(super::parse_windows_events("<Event><System>", 0, u64::MAX).0.is_empty());
    }

    #[test]
    fn windows_event_status_does_not_claim_unverified_registry_or_dump_samples() {
        let status = super::windows_status(2, 0, false);
        assert!(!status.contains("registry"));
        assert!(!status.contains("dump"));
    }

    #[test]
    fn matching_windows_records_disclose_truncation_below_the_query_cap() {
        let event = r#"<Event><System><Provider Name="Display"/><EventID>4101</EventID><TimeCreated SystemTime="2026-11-04T10:00:00Z"/></System></Event>"#;
        for count in [60, 61] {
            let xml = format!("<Events>{}</Events>", event.repeat(count));
            let (records, capped) = super::parse_windows_events(&xml, 0, i64::MAX as u64);
            assert_eq!(records.len(), 60);
            assert_eq!(capped, count > 60);
            assert_eq!(
                super::windows_status(2, records.len(), capped).starts_with("collected (incomplete):"),
                count > 60
            );
        }
        let (combined, capped) = super::bounded_records((0..80).map(|n| n.to_string()));
        assert_eq!(combined.len(), 60);
        assert!(capped, "the combined channels have the same report limit");
    }

    #[test]
    fn capped_windows_query_is_inconclusive() {
        let events = (0..1000).map(|_| "<Event/>").collect::<String>();
        let xml = format!("<Events>{events}</Events>");
        assert_eq!(super::windows_event_count(&xml), 1000);
        assert!(super::windows_event_count("<Events><Event/></Events>") < 1000);
        assert!(super::windows_status(2, 0, true).starts_with("collected (incomplete):"));
        assert!(super::windows_status(1, 2, false).starts_with("collected (partial):"));
    }
}

#[cfg(all(test, unix))]
mod timeout_tests {
    use super::*;

    #[test]
    fn inherited_stdout_cannot_extend_the_collection_deadline() {
        for script in ["sleep 2 & exit 0", "sleep 2 & wait"] {
            let started = Instant::now();
            let result = output_before(
                std::process::Command::new("sh").args(["-c", script]),
                started + Duration::from_millis(50),
            );
            assert!(started.elapsed() < Duration::from_secs(1), "{script}");
            assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        }
    }

    #[test]
    fn os_command_is_killed_at_its_deadline() {
        let started = Instant::now();
        let result = output_before(
            std::process::Command::new("sh").args(["-c", "exec sleep 5"]),
            started + Duration::from_millis(50),
        );
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
