//! What Windows itself recorded of a session's end, read from its event log
//! with the GPU reset records (`os_events::collect`, Windows only), when
//! the viewer's own files cannot tell it:
//!
//! - a restart of Windows under the viewer: the unclean-shutdown record of
//!   the next boot (Kernel-Power 41) and its bugcheck, if Windows stopped on
//!   one (Kernel-Power 41's `BugcheckCode`, or the BugCheck record 1001 that
//!   Windows Error Reporting files when that boot reads the dump);
//! - an end the viewer's handlers never see: a fast fail (exit code
//!   0xC0000409: an abort, a security check of the C runtime or a driver)
//!   bypasses every handler of the process, and Windows' own "Application
//!   Error" 1000 names the module and offset of the fault, Windows Error
//!   Reporting's BEX record (1001) the fast fail's code; a window Windows
//!   ended as not responding (0xCFFFFFFF) has its "Application Hang" 1002.
//!
//! Each row says what Windows recorded and when, never that it caused the
//! end. The records are told by their providers, ids and fields, which are
//! the same in every language of Windows, never by a message.
//!
//! The parsers keep only fixed shapes (codes, a module's file name, its
//! version and offset) in `os-end-records.txt`, one record a line; paths,
//! report ids and the rest of each event stay in the event log. The report
//! (`rows`) checks every line again before it publishes anything.
//!
//! The event shapes were read on Windows 11 (Application Error 1000 with
//! named data, a fast fail of the offline demo) and follow Microsoft's
//! documentation of Kernel-Power 41; the order of Windows Error Reporting's
//! 1001 fields (the event name, then response, cab id and P1 to P10) is the
//! one `os_events` already reads for its LiveKernelEvent reports.

/// The records of one session, beside its other files.
pub const FILE: &str = "os-end-records.txt";

/// The next boot's records are looked for this long after it started: the
/// BugCheck record waits for the dump to be read, after the user logs in.
#[cfg(any(windows, test))]
const AFTER_BOOT: i64 = 15 * 60;

/// How long after the last sign of life the System log is read: a next
/// boot later than the report's restart window (`summary::RESTART_WINDOW`,
/// whose "Windows started again right after" this row explains) is not
/// taken for the session's end, and its records come within `AFTER_BOOT`.
#[cfg(windows)]
pub const RESTART_SPAN: u64 = super::summary::RESTART_WINDOW + AFTER_BOOT as u64;

/// WER files its BEX record once it has read the fault: within this after
/// the Application Error.
#[cfg(any(windows, test))]
const BEX_AFTER: i64 = 120;

#[cfg(any(windows, test))]
struct Event {
    id: u32,
    provider: String,
    unix: i64,
    /// The event's data in order, with their names when Windows gives them.
    data: Vec<(Option<String>, String)>,
}

#[cfg(any(windows, test))]
impl Event {
    /// The data named `name`, else the one at `index` when the event gives
    /// none of its data a name (older Windows writes them in order).
    fn field(&self, name: &str, index: usize) -> Option<&str> {
        if self.data.iter().any(|(key, _)| key.is_some()) {
            self.data
                .iter()
                .find(|(key, _)| key.as_deref() == Some(name))
                .map(|(_, value)| value.trim())
        } else {
            self.nth(index)
        }
    }

    /// The data at `index`, whatever its name.
    fn nth(&self, index: usize) -> Option<&str> {
        self.data.get(index).map(|(_, value)| value.trim())
    }

    fn is(&self, id: u32, provider: &str) -> bool {
        self.id == id && self.provider.eq_ignore_ascii_case(provider)
    }
}

#[cfg(any(windows, test))]
fn events(xml: &str) -> Vec<Event> {
    let Ok(document) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    document
        .descendants()
        .filter(|node| node.tag_name().name() == "Event")
        .filter_map(|event| {
            let system = event.children().find(|node| node.tag_name().name() == "System")?;
            let child = |name: &str| system.children().find(|node| node.tag_name().name() == name);
            let id = child("EventID")?.text()?.trim().parse().ok()?;
            let provider = child("Provider")?.attribute("Name")?.to_owned();
            let created = child("TimeCreated")?.attribute("SystemTime")?;
            let unix = chrono::DateTime::parse_from_rfc3339(created).ok()?.timestamp();
            let data = event
                .descendants()
                .filter(|node| node.tag_name().name() == "Data")
                .map(|node| (node.attribute("Name").map(str::to_owned), node.text().unwrap_or("").to_owned()))
                .collect();
            Some(Event { id, provider, unix, data })
        })
        .collect()
}

/// How the boot the session ran in ended, from the System log, when
/// Windows started again after the session's last sign of life
/// (`last_seen`): its bugcheck, an unclean end with no bugcheck code (the
/// power button held, or not: power loss, a hard hang, the reset button,
/// or a bugcheck Windows could not write), its shutdown begun
/// (Kernel-General 13, which that boot writes as it goes down), or no record. The
/// next boot is the first start (Kernel-General 12) after `last_seen`,
/// taken only within the report's restart window (a later one may follow
/// another end); its records are the ones from its start to 15 minutes
/// later, before any boot after it. None without such a start.
/// `system_xml` must hold the oldest records from `last_seen` on
/// (`os_events` asks for them in that order): a later boot's alone would
/// be taken for the next one.
#[cfg(any(windows, test))]
pub fn restart_record(system_xml: &str, last_seen: u64) -> Option<String> {
    let last_seen = last_seen.min(i64::MAX as u64) as i64;
    let events = events(system_xml);
    let mut boots: Vec<i64> = events
        .iter()
        .filter(|event| event.is(12, "Microsoft-Windows-Kernel-General") && event.unix > last_seen)
        .map(|event| event.unix)
        .collect();
    boots.sort_unstable();
    let next = *boots
        .first()
        .filter(|next| **next - last_seen <= super::summary::RESTART_WINDOW as i64)?;
    let end = boots.get(1).map_or(next + AFTER_BOOT, |after| (*after - 1).min(next + AFTER_BOOT));
    // written by the next boot: a record before its start is an earlier one's
    let window = |event: &&Event| event.unix >= next && event.unix <= end;
    // WER's BugCheck record: `param1` is "0x00000116 (0x…, 0x…, 0x…, 0x…)"
    let bugcheck = events
        .iter()
        .filter(window)
        .filter(|event| event.is(1001, "Microsoft-Windows-WER-SystemErrorReporting"))
        .find_map(|event| event.data.iter().find_map(|(_, value)| bugcheck_param(value)));
    let unclean = events
        .iter()
        .filter(window)
        .find(|event| event.is(41, "Microsoft-Windows-Kernel-Power"));
    // the ending boot's own record that it was shutting down or restarting
    let shutting_down = events
        .iter()
        .any(|event| event.is(13, "Microsoft-Windows-Kernel-General") && event.unix >= last_seen && event.unix <= next);
    // Kernel-Power 41 gives the code in decimal: 278 is 0x116
    let code = bugcheck.or_else(|| {
        unclean
            .and_then(|event| event.field("BugcheckCode", 0))
            .and_then(|code| code.parse::<u32>().ok())
            .filter(|code| *code != 0)
    });
    let how = match (code, unclean) {
        (Some(code), _) => format!("bugcheck {code:x}"),
        (None, Some(event)) => {
            let pressed = event
                .field("PowerButtonTimestamp", 6)
                .and_then(|stamp| stamp.parse::<u64>().ok())
                .is_some_and(|stamp| stamp != 0);
            if pressed { "power-button" } else { "unclean" }.to_owned()
        }
        (None, None) if shutting_down => "shutdown".to_owned(),
        // Windows does not always write its unclean-shutdown record: its
        // absence tells nothing either way
        (None, None) => "unrecorded".to_owned(),
    };
    Some(format!("restart {} {how}", next - last_seen))
}

#[cfg(any(windows, test))]
fn bugcheck_param(value: &str) -> Option<u32> {
    let code = value.trim().strip_prefix("0x")?;
    let code = code.split([' ', '(']).next()?;
    (code.len() <= 8)
        .then(|| u32::from_str_radix(code, 16).ok())
        .flatten()
        .filter(|code| *code != 0)
}

/// Whether the next boot's records may tell how the session ended: the
/// watcher did not see the viewer stop (`exit_seen`) and Windows started
/// (`boot`) after the last sign of life (`last_seen`). `restart_record`
/// then checks that it started right after.
#[cfg(any(windows, test))]
pub fn may_have_restarted(exit_seen: bool, boot: Option<u64>, last_seen: u64) -> bool {
    !exit_seen && boot.is_some_and(|boot| boot > last_seen)
}

/// The session's own records in the Application log, between `since` and
/// `until` (Unix seconds), each with its time from the session's `end`:
/// Application Error 1000 and Application Hang 1002
/// of the viewer's executable `exe` run as the process `pid` created at
/// `process_started` (a FILETIME, as `GetProcessTimes` gives it and the
/// records write it: a pid is reused, its creation time is not), and the
/// fast fail's code from Windows Error Reporting's BEX record (1001),
/// which names no process: it is taken only with the session's fault it
/// follows, and when no other process of `exe` failed at the same place.
/// `complete`: the log gave every record of the window. One cut short can
/// lack another process's failure at that place: the code is left out.
#[cfg(any(windows, test))]
pub fn app_records(
    app_xml: &str,
    complete: bool,
    pid: u32,
    process_started: u64,
    exe: &str,
    end: u64,
    (since, until): (u64, u64),
) -> Vec<String> {
    let end = end.min(i64::MAX as u64) as i64;
    let (since, until) = (since.min(i64::MAX as u64) as i64, until.min(i64::MAX as u64) as i64);
    let events = events(app_xml);
    let in_window = |event: &&Event| event.unix >= since && event.unix <= until;
    let of_exe = |event: &Event| event.field("AppName", 0).is_some_and(|name| name.eq_ignore_ascii_case(exe));
    // a process by its id and its creation time, both in hexadecimal
    let ours = |id: Option<&str>, created: Option<&str>| {
        process_started != 0 && id.and_then(hex_number) == Some(u64::from(pid)) && created.and_then(hex_number) == Some(process_started)
    };
    let faults = || events.iter().filter(in_window).filter(|event| event.is(1000, "Application Error"));
    let mut records = Vec::new();
    let fault = faults()
        .find(|event| of_exe(event) && ours(event.field("ProcessId", 8), event.field("ProcessCreationTime", 9)))
        .and_then(fault_of);
    if let Some((at, code, module, version, offset)) = &fault {
        records.push(format!("fault {code} {module} {version} {offset} {}", at - end));
        // WER's BEX record names no process: only one of a fast fail of the
        // session's own (its Application Error), at the same module and
        // offset, filed right after it, when no other process of the viewer
        // failed at that place in the window and no other such record gives
        // another code
        let alike = faults()
            .filter(|event| of_exe(event))
            .filter_map(fault_of)
            .filter(|(_, other_code, other_module, _, other_offset)| {
                other_code == code && other_module.eq_ignore_ascii_case(module) && other_offset == offset
            })
            .count();
        if complete && code == "c0000409" && alike == 1 {
            let mut codes: Vec<u32> = events
                .iter()
                .filter(|event| event.is(1001, "Windows Error Reporting"))
                .filter(|event| event.unix >= *at && event.unix <= at + BEX_AFTER)
                .filter_map(|event| fast_fail_code(event, exe, module, offset))
                .collect();
            codes.sort_unstable();
            codes.dedup();
            if let [code] = codes.as_slice() {
                records.push(format!("fastfail {code}"));
            }
        }
    }
    if let Some(hang) = events
        .iter()
        .filter(in_window)
        .filter(|event| event.is(1002, "Application Hang"))
        // by their order: the names newer Windows gives these fields were
        // not seen on a real record, and the process's identity checks them
        .find(|event| event.nth(0).is_some_and(|name| name.eq_ignore_ascii_case(exe)) && ours(event.nth(2), event.nth(3)))
    {
        // a text of Windows', perhaps in its own language: only the known
        // ones are named
        let kind = match hang.nth(9).map(str::to_ascii_lowercase).as_deref() {
            Some("top level window is idle") => "idle",
            Some("quiesce") => "quiesce",
            Some("cross-process") => "cross-process",
            Some("cross-thread") => "cross-thread",
            _ => "unknown",
        };
        records.push(format!("hang {kind} {}", hang.unix - end));
    }
    records
}

/// An Application Error's time, exception code, module, its version and the
/// offset of the fault, in their fixed shapes.
#[cfg(any(windows, test))]
fn fault_of(event: &Event) -> Option<(i64, String, &str, &str, String)> {
    let code = event.field("ExceptionCode", 6).and_then(|code| hex_fixed(code, 8))?;
    let module = event.field("ModuleName", 3).and_then(module_name)?;
    let version = event.field("ModuleVersion", 4).and_then(version).unwrap_or("-");
    let offset = event.field("FaultingOffset", 7).and_then(|offset| hex_fixed(offset, 16))?;
    Some((event.unix, code, module, version, offset))
}

/// P9 of a BEX record (a fast fail, P8 0xC0000409) of `exe` (P1) at
/// `module` (P4) and `offset` (P7): the fields follow the event's name,
/// then its response and cab id. P9 is written 8 or 16 digits wide.
#[cfg(any(windows, test))]
fn fast_fail_code(event: &Event, exe: &str, module: &str, offset: &str) -> Option<u32> {
    let values: Vec<&str> = event.data.iter().map(|(_, value)| value.trim()).collect();
    let name = values
        .iter()
        .position(|value| value.eq_ignore_ascii_case("BEX64") || value.eq_ignore_ascii_case("BEX"))?;
    let p = |n: usize| values.get(name + 2 + n).copied();
    if !p(1)?.eq_ignore_ascii_case(exe)
        || !p(4)?.eq_ignore_ascii_case(module)
        || hex_fixed(p(7)?, 16)? != offset
        || hex_fixed(p(8)?, 8)? != "c0000409"
    {
        return None;
    }
    u32::from_str_radix(&hex_fixed(p(9)?, 16)?, 16).ok().filter(|code| *code <= 0xFFFF)
}

/// A hexadecimal number with or without its `0x`.
#[cfg(any(windows, test))]
fn hex_number(value: &str) -> Option<u64> {
    let digits = value.trim().trim_start_matches("0x").trim_start_matches("0X");
    (!digits.is_empty() && digits.len() <= 16)
        .then(|| u64::from_str_radix(digits, 16).ok())
        .flatten()
}

/// Lower-case hexadecimal of at most `max` digits, without its `0x` and
/// leading zeros (one zero for zero).
#[cfg(any(windows, test))]
fn hex_fixed(value: &str, max: usize) -> Option<String> {
    let digits = value.trim().trim_start_matches("0x").trim_start_matches("0X");
    if digits.is_empty() || digits.len() > max || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let trimmed = digits.trim_start_matches('0');
    Some(if trimmed.is_empty() { "0" } else { trimmed }.to_ascii_lowercase())
}

/// A module's file name as Windows names it (`nvoglv64.dll`), never a path;
/// "unknown" when the fault was in no module.
fn module_name(value: &str) -> Option<&str> {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    let plain =
        !value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    (plain && (lower == "unknown" || [".dll", ".exe", ".sys", ".drv"].iter().any(|ext| lower.ends_with(ext)))).then_some(value)
}

/// A file version: digits and points.
fn version(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 32 && value.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then_some(value)
}

fn short_hex(value: &str, max: usize) -> Option<&str> {
    (!value.is_empty() && value.len() <= max && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then_some(value)
}

/// A time in seconds from the session's end, within a day of it.
fn seconds(value: &str) -> Option<i64> {
    value.parse().ok().filter(|seconds: &i64| seconds.unsigned_abs() <= 86_400)
}

fn when(seconds: i64) -> String {
    match seconds {
        0 => "at the end".to_owned(),
        ..0 => format!("{} s before the end", -seconds),
        _ => format!("{seconds} s after the end"),
    }
}

/// The report's rows for the records of `os-end-records.txt`, each line
/// checked again: a line of another shape is left out.
pub fn rows(text: &str) -> Vec<(&'static str, String)> {
    let mut restart = None;
    let mut fault = None;
    let mut fast_fail = None;
    let mut hang = None;
    for line in text.lines().take(8) {
        let words: Vec<&str> = line.split(' ').collect();
        match words.as_slice() {
            ["restart", after, how @ ..] => {
                let how = match how {
                    ["bugcheck", code] => short_hex(code, 8).and_then(|code| u32::from_str_radix(code, 16).ok()).map(|code| {
                        let name = bugcheck_name(code).map(|name| format!(" ({name})")).unwrap_or_default();
                        format!("its records give bugcheck 0x{code:X}{name}")
                    }),
                    ["unclean"] => Some(
                        "its records give an unclean shutdown with no bugcheck code (power loss, a hard hang, the reset button, or a bugcheck Windows could not write)"
                            .to_owned(),
                    ),
                    ["power-button"] => Some(
                        "its records give an unclean shutdown with no bugcheck code, the power button held".to_owned(),
                    ),
                    ["shutdown"] => Some("Windows had recorded that it was shutting down".to_owned()),
                    ["unrecorded"] => Some("no record found of how it had stopped".to_owned()),
                    _ => None,
                };
                if let (Some(after), Some(how)) = (seconds(after).filter(|after| *after >= 0), how) {
                    restart = Some(format!("Windows started again {after} s after the last sign of life; {how}"));
                }
            }
            ["fault", code, module, version_text, offset, at] => {
                if let (Some(code), Some(module), Some(offset), Some(at)) = (
                    short_hex(code, 8).and_then(|code| u32::from_str_radix(code, 16).ok()),
                    module_name(module),
                    short_hex(offset, 16),
                    seconds(at),
                ) {
                    let version_text = version(version_text).map(|version| format!(" {version}")).unwrap_or_default();
                    fault = Some((format!("0x{code:08X} in {module}{version_text} at +0x{offset}"), when(at)));
                }
            }
            ["fastfail", code] => {
                if let Ok(code) = code.parse::<u32>()
                    && code <= 0xFFFF
                {
                    let name = fast_fail_name(code).map(|name| format!(" ({name})")).unwrap_or_default();
                    fast_fail = Some(format!("fast fail code {code}{name}"));
                }
            }
            ["hang", kind, at] => {
                let kind = match *kind {
                    "idle" => Some("top-level window idle, taking no message"),
                    "quiesce" => Some("window waiting to quiesce"),
                    "cross-process" => Some("window waiting on another process"),
                    "cross-thread" => Some("window waiting on another thread"),
                    "unknown" => Some("kind not known"),
                    _ => None,
                };
                if let (Some(kind), Some(at)) = (kind, seconds(at)) {
                    hang = Some(format!("closed as not responding ({kind}), recorded {}", when(at)));
                }
            }
            _ => {}
        }
    }
    let mut rows = Vec::new();
    if let Some(restart) = restart {
        rows.push(("Windows restart", restart));
    }
    // the code belongs to the fault: alone it tells nothing of the session
    if let Some((fault, when)) = fault {
        let fast_fail = fast_fail.map(|code| format!(", {code}")).unwrap_or_default();
        rows.push(("Windows error record", format!("{fault}{fast_fail}, recorded {when}")));
    }
    if let Some(hang) = hang {
        rows.push(("Windows hang record", hang));
    }
    rows
}

/// The usual bugchecks of a viewer's crash: the video driver's, memory's,
/// a driver's, the hardware's. Others are given by their code alone.
fn bugcheck_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0x0A => "IRQL_NOT_LESS_OR_EQUAL",
        0x1A => "MEMORY_MANAGEMENT",
        0x1E => "KMODE_EXCEPTION_NOT_HANDLED",
        0x3B => "SYSTEM_SERVICE_EXCEPTION",
        0x50 => "PAGE_FAULT_IN_NONPAGED_AREA",
        0x7E => "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED",
        0x9F => "DRIVER_POWER_STATE_FAILURE",
        0xC2 => "BAD_POOL_CALLER",
        0xD1 => "DRIVER_IRQL_NOT_LESS_OR_EQUAL",
        0xEF => "CRITICAL_PROCESS_DIED",
        0x101 => "CLOCK_WATCHDOG_TIMEOUT",
        0x10E => "VIDEO_MEMORY_MANAGEMENT_INTERNAL",
        0x113 => "VIDEO_DXGKRNL_FATAL_ERROR",
        0x116 => "VIDEO_TDR_FAILURE",
        0x117 => "VIDEO_TDR_TIMEOUT_DETECTED",
        0x119 => "VIDEO_SCHEDULER_INTERNAL_ERROR",
        0x124 => "WHEA_UNCORRECTABLE_ERROR",
        0x133 => "DPC_WATCHDOG_VIOLATION",
        0x139 => "KERNEL_SECURITY_CHECK_FAILURE",
        0x13A => "KERNEL_MODE_HEAP_CORRUPTION",
        _ => return None,
    })
}

/// The fast fail codes of winnt.h (`FAST_FAIL_*`) a crash may carry.
fn fast_fail_name(code: u32) -> Option<&'static str> {
    Some(match code {
        2 => "stack buffer overrun",
        3 => "corrupt list entry",
        4 => "incorrect stack",
        5 => "invalid argument",
        7 => "fatal application exit",
        8 => "range check failure",
        10 => "Control Flow Guard: invalid indirect call",
        14 => "invalid reference count",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(rfc3339: &str) -> u64 {
        chrono::DateTime::parse_from_rfc3339(rfc3339).unwrap().timestamp() as u64
    }

    fn event(provider: &str, id: u32, time: &str, data: &str) -> String {
        format!(
            "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}'/><EventID>{id}</EventID><TimeCreated SystemTime='{time}'/></System><EventData>{data}</EventData></Event>"
        )
    }

    fn boot(time: &str) -> String {
        event("Microsoft-Windows-Kernel-General", 12, time, "<Data Name='StartTime'>x</Data>")
    }

    fn power(time: &str, code: u32, button: u64) -> String {
        event(
            "Microsoft-Windows-Kernel-Power",
            41,
            time,
            &format!(
                "<Data Name='BugcheckCode'>{code}</Data><Data Name='BugcheckParameter1'>0x0</Data><Data Name='SleepInProgress'>0</Data><Data Name='PowerButtonTimestamp'>{button}</Data>"
            ),
        )
    }

    fn system(events: &[String]) -> String {
        format!("<Events>{}</Events>", events.concat())
    }

    const SEEN: &str = "2026-11-16T10:00:00Z";

    fn restart(events: &[String]) -> Option<String> {
        restart_record(&system(events), at(SEEN))
    }

    #[test]
    fn a_bugcheck_restart_names_its_code_from_either_record() {
        // Kernel-Power 41 alone: its code is decimal (278 is 0x116)
        assert_eq!(
            restart(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 278, 0)]).as_deref(),
            Some("restart 60 bugcheck 116")
        );
        // the BugCheck record of WER, its dump's path left out
        let bugcheck = event(
            "Microsoft-Windows-WER-SystemErrorReporting",
            1001,
            "2026-11-16T10:04:00Z",
            r"<Data Name='param1'>0x0000001a (0x0000000000041792, 0xffffe0000c0e3000, 0x0000000000000000, 0x0000000000000000)</Data><Data Name='param2'>C:\Windows\MEMORY.DMP</Data><Data Name='param3'>id</Data>",
        );
        assert_eq!(
            restart(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 0, 0), bugcheck]).as_deref(),
            Some("restart 60 bugcheck 1a")
        );
        assert_eq!(
            rows("restart 60 bugcheck 1a\n"),
            [(
                "Windows restart",
                "Windows started again 60 s after the last sign of life; its records give bugcheck 0x1A (MEMORY_MANAGEMENT)".to_owned()
            )]
        );
        assert!(rows_of("restart 60 bugcheck 1d4").ends_with("bugcheck 0x1D4"));
    }

    fn rows_of(text: &str) -> String {
        rows(text).into_iter().map(|(_, value)| value).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn an_unclean_restart_without_a_bugcheck_says_whether_the_power_button_was_held() {
        assert_eq!(
            restart(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 0, 0)]).as_deref(),
            Some("restart 60 unclean")
        );
        assert_eq!(
            restart(&[
                boot("2026-11-16T10:01:00Z"),
                power("2026-11-16T10:01:20Z", 0, 133_000_000_000_000_000),
            ])
            .as_deref(),
            Some("restart 60 power-button")
        );
        assert!(rows_of("restart 60 unclean").contains("an unclean shutdown with no bugcheck code (power loss"));
        assert!(rows_of("restart 60 power-button").ends_with("the power button held"));
        // the order of older Windows, with no names
        let old = event(
            "Microsoft-Windows-Kernel-Power",
            41,
            "2026-11-16T10:01:20Z",
            "<Data>0</Data><Data>0x0</Data><Data>0x0</Data><Data>0x0</Data><Data>0x0</Data><Data>0</Data><Data>5</Data>",
        );
        assert_eq!(
            restart(&[boot("2026-11-16T10:01:00Z"), old]).as_deref(),
            Some("restart 60 power-button")
        );
    }

    #[test]
    fn only_the_next_boots_records_tell_the_sessions_end() {
        // no start after the last sign of life: no restart to tell
        assert_eq!(
            restart(&[boot("2026-11-16T09:00:00Z"), power("2026-11-16T09:00:20Z", 278, 0)]),
            None
        );
        // no unclean-shutdown record at the next boot (Windows does not
        // always write one); the one of a boot after it is another
        // session's
        assert_eq!(
            restart(&[
                boot("2026-11-16T10:01:00Z"),
                boot("2026-11-16T10:05:00Z"),
                power("2026-11-16T10:05:20Z", 278, 0),
            ])
            .as_deref(),
            Some("restart 60 unrecorded")
        );
        assert!(rows_of("restart 60 unrecorded").ends_with("no record found of how it had stopped"));
        // past 15 minutes after the next start: not looked at
        assert_eq!(
            restart(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:20:00Z", 278, 0)]).as_deref(),
            Some("restart 60 unrecorded")
        );
        // a record from before the next boot is an earlier boot's
        let earlier = event(
            "Microsoft-Windows-WER-SystemErrorReporting",
            1001,
            "2026-11-16T10:00:01Z",
            "<Data Name='param1'>0x0000001a (0x0)</Data>",
        );
        assert_eq!(
            restart(&[earlier, boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 278, 0)]).as_deref(),
            Some("restart 60 bugcheck 116")
        );
        // a start later than the report's restart window may follow another
        // end: nothing is told of it
        assert_eq!(
            restart(&[boot("2026-11-16T10:03:01Z"), power("2026-11-16T10:03:20Z", 278, 0)]),
            None
        );
        assert_eq!(
            restart(&[boot("2026-11-16T10:03:00Z"), power("2026-11-16T10:03:20Z", 278, 0)]).as_deref(),
            Some("restart 180 bugcheck 116")
        );
        // another provider's 41 or 12 counts for nothing
        assert_eq!(
            restart(&[
                event("Other", 12, "2026-11-16T10:01:00Z", ""),
                event("Other", 41, "2026-11-16T10:01:20Z", "<Data Name='BugcheckCode'>278</Data>"),
            ]),
            None
        );
        assert_eq!(restart_record("<Events><Event>", at(SEEN)), None);
    }

    #[test]
    fn a_shutdown_begun_before_the_next_start_is_told_as_such() {
        let shutdown = |time: &str| event("Microsoft-Windows-Kernel-General", 13, time, "<Data Name='StopTime'>x</Data>");
        let next = boot("2026-11-16T10:01:00Z");
        assert_eq!(
            restart(&[shutdown("2026-11-16T10:00:20Z"), next.clone()]).as_deref(),
            Some("restart 60 shutdown")
        );
        assert!(rows_of("restart 60 shutdown").ends_with("Windows had recorded that it was shutting down"));
        // the next boot's own shutdown, later, is not the session's
        assert_eq!(
            restart(&[next.clone(), shutdown("2026-11-16T10:02:00Z")]).as_deref(),
            Some("restart 60 unrecorded")
        );
        // Windows stopped on a bugcheck while it shut down
        let xml = [shutdown("2026-11-16T10:00:20Z"), next, power("2026-11-16T10:01:20Z", 0x9F, 0)];
        assert_eq!(restart(&xml).as_deref(), Some("restart 60 bugcheck 9f"));
    }

    #[test]
    fn a_restart_is_looked_for_only_when_the_exit_was_not_seen() {
        assert!(may_have_restarted(false, Some(1_060), 1_000));
        // the watcher saw the viewer stop: Windows did not end it
        assert!(!may_have_restarted(true, Some(1_060), 1_000));
        // no start since, or not known
        assert!(!may_have_restarted(false, Some(900), 1_000));
        assert!(!may_have_restarted(false, None, 1_000));
    }

    const STARTED: &str = "2026-12-16T15:37:56Z";

    /// Application Error 1000 as Windows 11 wrote it for the demo's fast
    /// fail (paths and report id changed).
    fn app_error(pid: &str, created: &str) -> String {
        event(
            "Application Error",
            1000,
            "2026-12-16T15:37:59.7574984Z",
            &format!(
                r"<Data Name='AppName'>aurora-viewer.exe</Data><Data Name='AppVersion'>0.9.15.50</Data><Data Name='AppTimeStamp'>6b1c7d25</Data><Data Name='ModuleName'>aurora-viewer.exe</Data><Data Name='ModuleVersion'>0.9.15.50</Data><Data Name='ModuleTimeStamp'>6b1c7d25</Data><Data Name='ExceptionCode'>c0000409</Data><Data Name='FaultingOffset'>0000000009eb96c1</Data><Data Name='ProcessId'>{pid}</Data><Data Name='ProcessCreationTime'>{created}</Data><Data Name='AppPath'>C:\Users\Jane Doe\Downloads\aurora-viewer.exe</Data><Data Name='ModulePath'>C:\Users\Jane Doe\Downloads\aurora-viewer.exe</Data><Data Name='IntegratorReportId'>00000000-0000-0000-0000-000000000000</Data><Data Name='PackageFullName'></Data><Data Name='PackageRelativeAppId'></Data>"
            ),
        )
    }

    /// A time as a FILETIME, in hexadecimal.
    fn filetime(rfc3339: &str) -> String {
        format!("0x{:x}", (at(rfc3339) + 11_644_473_600) * 10_000_000)
    }

    fn app(events: &[String]) -> Vec<String> {
        app_of(events, true)
    }

    fn app_of(events: &[String], complete: bool) -> Vec<String> {
        let xml = format!("<Events>{}</Events>", events.concat());
        app_records(
            &xml,
            complete,
            0x1ed0,
            (at(STARTED) + 11_644_473_600) * 10_000_000,
            "aurora-viewer.exe",
            at("2026-12-16T15:38:00Z"),
            (at("2026-12-16T15:36:00Z"), at("2026-12-16T15:43:00Z")),
        )
    }

    #[test]
    fn the_sessions_application_error_gives_its_module_and_offset_never_a_path() {
        let records = app(&[app_error("0x1ed0", &filetime(STARTED))]);
        assert_eq!(records, ["fault c0000409 aurora-viewer.exe 0.9.15.50 9eb96c1 -1"]);
        let row = rows_of(&records.join("\n"));
        assert_eq!(
            row,
            "0xC0000409 in aurora-viewer.exe 0.9.15.50 at +0x9eb96c1, recorded 1 s before the end"
        );
        assert!(!row.contains("Jane"));
    }

    /// `wevtutil` writes in the PC's code page: a path with letters of
    /// another language reaches the parser with bytes that are not UTF-8.
    #[test]
    fn a_record_of_windows_in_another_language_is_read_whatever_its_code_page() {
        let names: [&[u8]; 4] = [
            b"J\xF6rg",          // German, Windows-1252
            b"Fran\x87ois",      // French, code page 850
            b"\x95\x5C\x8E\xA6", // Japanese, Shift-JIS: a trail byte that is a backslash
            b"\xC8\xE2\xE0\xED", // Russian, Windows-1251
        ];
        for name in names {
            let xml = format!("<Events>{}</Events>", fault());
            let (before, after) = xml.split_once("Jane Doe").unwrap();
            let bytes = [before.as_bytes(), name, after.as_bytes()].concat();
            let xml = String::from_utf8_lossy(&bytes);
            assert_eq!(app(&[xml.into_owned()]), ["fault c0000409 aurora-viewer.exe 0.9.15.50 9eb96c1 -1"]);
        }
    }

    #[test]
    fn another_process_or_an_earlier_one_with_the_same_pid_is_not_the_session() {
        assert!(app(&[app_error("0x1ed1", &filetime(STARTED))]).is_empty());
        assert!(app(&[app_error("0x1ed0", &filetime("2026-12-16T12:00:00Z"))]).is_empty());
        // a creation time a second off, or none, is another process's
        let second_off = format!("0x{:x}", (at(STARTED) + 11_644_473_600) * 10_000_000 + 10_000_000);
        assert!(app(&[app_error("0x1ed0", &second_off)]).is_empty());
        assert!(app(&[app_error("0x1ed0", "")]).is_empty());
        // another program's, with the same pid and creation time
        let other = fault().replace("<Data Name='AppName'>aurora-viewer.exe", "<Data Name='AppName'>other.exe");
        assert!(app(&[other]).is_empty());
        // out of the window
        let late = app_error("0x1ed0", &filetime(STARTED)).replace("2026-12-16T15:37:59.7574984Z", "2026-12-16T16:00:00Z");
        assert!(app(&[late]).is_empty());
        // a module given as a path is not published
        let path = app_error("0x1ed0", &filetime(STARTED)).replace(
            "<Data Name='ModuleName'>aurora-viewer.exe",
            r"<Data Name='ModuleName'>C:\x\evil.dll",
        );
        assert!(app(&[path]).is_empty());
        assert!(app(&["<Event>".to_owned()]).is_empty());
    }

    fn wer(name: &str, exe: &str, code: &str, p9: &str) -> String {
        wer_at(name, exe, "0000000009eb96c1", code, p9, "2026-12-16T15:38:02Z")
    }

    fn wer_at(name: &str, exe: &str, offset: &str, code: &str, p9: &str, time: &str) -> String {
        let data = [
            "2167198429836290000",
            "4",
            name,
            "Not available",
            "0",
            exe,
            "0.9.15.50",
            "6b1c7d25",
            "aurora-viewer.exe",
            "0.9.15.50",
            "6b1c7d25",
            offset,
            code,
            p9,
            "",
            r"\\?\C:\ProgramData\Microsoft\Windows\WER\Temp\x.xml",
        ]
        .iter()
        .map(|value| format!("<Data>{value}</Data>"))
        .collect::<String>();
        event("Windows Error Reporting", 1001, time, &data)
    }

    fn fault() -> String {
        app_error("0x1ed0", &filetime(STARTED))
    }

    #[test]
    fn a_bex_record_of_the_sessions_fast_fail_gives_its_code() {
        // P9 at either width
        for p9 in ["00000007", "0000000000000007"] {
            let records = app(&[fault(), wer("BEX64", "aurora-viewer.exe", "c0000409", p9)]);
            assert_eq!(records, ["fault c0000409 aurora-viewer.exe 0.9.15.50 9eb96c1 -1", "fastfail 7"]);
        }
        let records = app(&[fault(), wer("BEX64", "aurora-viewer.exe", "c0000409", "00000007")]);
        assert_eq!(
            rows_of(&records.join("\n")),
            "0xC0000409 in aurora-viewer.exe 0.9.15.50 at +0x9eb96c1, fast fail code 7 (fatal application exit), recorded 1 s before the end"
        );
    }

    /// A log cut short can lack the failure of another process at the same
    /// place, whose code this would be: the session's fault alone is told.
    #[test]
    fn a_log_cut_short_gives_the_fault_without_a_fast_fail_code() {
        let events = [fault(), wer("BEX64", "aurora-viewer.exe", "c0000409", "00000007")];
        assert_eq!(app_of(&events, false), ["fault c0000409 aurora-viewer.exe 0.9.15.50 9eb96c1 -1"]);
        assert_eq!(app_of(&events, true).len(), 2);
    }

    #[test]
    fn a_bex_record_not_tied_to_the_sessions_fault_gives_nothing() {
        let only_fault = |bex: String| app(&[fault(), bex]).len() == 1;
        // another program's, another exception's, another event's
        assert!(only_fault(wer("BEX64", "other.exe", "c0000409", "00000007")));
        assert!(only_fault(wer("BEX64", "aurora-viewer.exe", "c0000005", "00000008")));
        assert!(only_fault(wer("APPCRASH", "aurora-viewer.exe", "c0000409", "00000007")));
        // another fault place, before the fault, long after it
        let other = |offset: &str, time: &str| wer_at("BEX64", "aurora-viewer.exe", offset, "c0000409", "00000007", time);
        assert!(only_fault(other("0000000001234567", "2026-12-16T15:38:02Z")));
        assert!(only_fault(other("0000000009eb96c1", "2026-12-16T15:37:00Z")));
        assert!(only_fault(other("0000000009eb96c1", "2026-12-16T15:41:00Z")));
        // a code out of range
        assert!(only_fault(wer("BEX64", "aurora-viewer.exe", "c0000409", "0000000100000007")));
        // two that disagree: which is the session's is not known
        let records = app(&[
            fault(),
            wer("BEX64", "aurora-viewer.exe", "c0000409", "00000007"),
            wer("BEX64", "aurora-viewer.exe", "c0000409", "00000002"),
        ]);
        assert_eq!(records.len(), 1);
        // alone, without the session's Application Error
        assert!(app(&[wer("BEX64", "aurora-viewer.exe", "c0000409", "00000007")]).is_empty());
        // another process of the viewer failed at the same place: whose
        // record it is is not known
        let twin = app_error("0x2000", &filetime("2026-12-16T15:30:00Z"));
        let records = app(&[fault(), twin, wer("BEX64", "aurora-viewer.exe", "c0000409", "00000007")]);
        assert_eq!(records.len(), 1);
        // the session's fault was not a fast fail
        let access = fault().replace("<Data Name='ExceptionCode'>c0000409", "<Data Name='ExceptionCode'>c0000005");
        let records = app(&[access, wer("BEX64", "aurora-viewer.exe", "c0000409", "00000007")]);
        assert_eq!(records, ["fault c0000005 aurora-viewer.exe 0.9.15.50 9eb96c1 -1"]);
        // a fast fail code alone is still checked when read back
        assert!(
            rows_of("fault c0000409 x.dll 1.0 ab 0\nfastfail 2").contains(", fast fail code 2 (stack buffer overrun), recorded at the end")
        );
        assert_eq!(rows_of("fastfail 2"), "");
    }

    #[test]
    fn the_sessions_application_hang_gives_its_kind() {
        let hang = |pid: &str, kind: &str| {
            event(
                "Application Hang",
                1002,
                "2026-12-16T15:40:00Z",
                &format!(
                    r"<Data>aurora-viewer.exe</Data><Data>0.9.15.50</Data><Data>{pid}</Data><Data>{}</Data><Data>4294967295</Data><Data>C:\Users\Jane Doe\aurora-viewer.exe</Data><Data>id</Data><Data></Data><Data></Data><Data>{kind}</Data>",
                    filetime(STARTED).trim_start_matches("0x")
                ),
            )
        };
        assert_eq!(app(&[hang("1ed0", "Top level window is idle")]), ["hang idle 120"]);
        assert_eq!(app(&[hang("1ed0", "Cross-process")]), ["hang cross-process 120"]);
        assert_eq!(app(&[hang("1ed0", "Cross-thread")]), ["hang cross-thread 120"]);
        // the text of a Windows in another language, or none
        for kind in [
            "Fenster der obersten Ebene im Leerlauf",
            "最上位ウィンドウがアイドル状態",
            "Fenêtre inactive",
            "",
        ] {
            assert_eq!(app(&[hang("1ed0", kind)]), ["hang unknown 120"]);
        }
        // the same fields with names
        let named = hang("1ed0", "Quiesce").replace("<Data>", "<Data Name='x'>");
        assert_eq!(app(&[named]), ["hang quiesce 120"]);
        assert!(app(&[hang("1ed1", "Quiesce")]).is_empty());
        assert_eq!(
            rows_of("hang idle 120"),
            "closed as not responding (top-level window idle, taking no message), recorded 120 s after the end"
        );
    }

    #[test]
    fn lines_of_another_shape_publish_nothing() {
        for line in [
            "restart 60 bugcheck zz",
            "restart 60 bugcheck 123456789",
            "restart -5 unclean",
            "restart Jane unclean",
            "restart 60 soon",
            "restart",
            r"fault c0000409 C:\Users\Jane\x.dll 1 10 0",
            "fault c0000409 x.dll 1 10 extra",
            "fault c0000409 x.dll 1 10 0 extra",
            "fault c0000409 notes.txt 1 10 0",
            "fault c0000409 x.dll 1 10 99999999999999999999",
            "fastfail seven",
            "hang Jane 0",
            "hang idle Jane",
            "Jane Doe",
        ] {
            assert!(rows(line).is_empty(), "{line}");
        }
        // a version of another shape is left out, the rest stays
        assert_eq!(
            rows_of("fault c0000409 x.dll 1;2 ab 3"),
            "0xC0000409 in x.dll at +0xab, recorded 3 s after the end"
        );
    }
}
