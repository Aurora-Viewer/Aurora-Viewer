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
            self.data.get(index).map(|(_, value)| value.trim())
        }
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
/// or a bugcheck Windows could not write), or no record of either. The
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
    // Kernel-Power 41 gives the code in decimal: 278 is 0x116
    let code = bugcheck.or_else(|| {
        unclean
            .and_then(|event| event.field("BugcheckCode", 0))
            .and_then(|code| code.parse::<u32>().ok())
            .filter(|code| *code != 0)
    });
    Some(match (code, unclean) {
        (Some(code), _) => format!("restart bugcheck {code:x}"),
        (None, Some(event)) => {
            let pressed = event
                .field("PowerButtonTimestamp", 6)
                .and_then(|stamp| stamp.parse::<u64>().ok())
                .is_some_and(|stamp| stamp != 0);
            if pressed { "restart power-button" } else { "restart unclean" }.to_owned()
        }
        // Windows does not always write its unclean-shutdown record: its
        // absence tells nothing either way
        (None, None) => "restart unrecorded".to_owned(),
    })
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

/// The session's own records in the Application log, between `since` and
/// `until` (Unix seconds): Application Error 1000 and Application Hang 1002
/// of the viewer's executable `exe` run as the process `pid` created at
/// `process_started` (a FILETIME, as `GetProcessTimes` gives it and the
/// records write it: a pid is reused, its creation time is not), and the
/// fast fail's code from Windows Error Reporting's BEX record (1001),
/// which names no process: it is taken only with the session's fault it
/// follows, and when no other process of `exe` failed at the same place.
#[cfg(any(windows, test))]
pub fn app_records(app_xml: &str, pid: u32, process_started: u64, exe: &str, since: u64, until: u64) -> Vec<String> {
    let (since, until) = (since.min(i64::MAX as u64) as i64, until.min(i64::MAX as u64) as i64);
    let events = events(app_xml);
    let in_window = |event: &&Event| event.unix >= since && event.unix <= until;
    let of_exe = |event: &Event| event.field("AppName", 0).is_some_and(|name| name.eq_ignore_ascii_case(exe));
    // the fields (name, index) of the process id and of its creation time
    let ours = |event: &Event, process: (&str, usize), created: (&str, usize)| {
        process_started != 0
            && of_exe(event)
            && event.field(process.0, process.1).and_then(hex_number) == Some(u64::from(pid))
            && event.field(created.0, created.1).and_then(hex_number) == Some(process_started)
    };
    let faults = || events.iter().filter(in_window).filter(|event| event.is(1000, "Application Error"));
    let mut records = Vec::new();
    let fault = faults()
        .find(|event| ours(event, ("ProcessId", 8), ("ProcessCreationTime", 9)))
        .and_then(fault_of);
    if let Some((at, code, module, version, offset)) = &fault {
        records.push(format!("fault {code} {module} {version} {offset}"));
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
        if code == "c0000409" && alike == 1 {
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
        .find(|event| ours(event, ("ProcessId", 2), ("StartTime", 3)))
    {
        let kind = match hang.field("HangType", 9).map(str::to_ascii_lowercase).as_deref() {
            Some("top level window is idle") => "idle",
            Some("quiesce") => "quiesce",
            Some("cross-process") => "cross-process",
            Some("unknown") | None => "unknown",
            Some(_) => "other",
        };
        records.push(format!("hang {kind}"));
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
            ["restart", "bugcheck", code] => {
                if let Some(code) = short_hex(code, 8).and_then(|code| u32::from_str_radix(code, 16).ok()) {
                    let name = bugcheck_name(code).map(|name| format!(" ({name})")).unwrap_or_default();
                    restart = Some(format!("stopped on bugcheck 0x{code:X}{name}"));
                }
            }
            ["restart", "unclean"] => {
                restart = Some(
                    "unclean shutdown with no bugcheck code recorded (power loss, a hard hang, the reset button, or a bugcheck Windows could not write)"
                        .to_owned(),
                )
            }
            ["restart", "power-button"] => {
                restart =
                    Some("unclean shutdown with no bugcheck code recorded, after the power button was held".to_owned())
            }
            ["restart", "unrecorded"] => restart = Some("no shutdown record found at the next start".to_owned()),
            ["fault", code, module, version_text, offset] => {
                if let (Some(code), Some(module), Some(offset)) = (
                    short_hex(code, 8).and_then(|code| u32::from_str_radix(code, 16).ok()),
                    module_name(module),
                    short_hex(offset, 16),
                ) {
                    let version_text = version(version_text).map(|version| format!(" {version}")).unwrap_or_default();
                    fault = Some(format!("0x{code:08X} in {module}{version_text} at +0x{offset}"));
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
            ["hang", kind] => {
                hang = match *kind {
                    "idle" => Some("the top-level window was idle (took no message)"),
                    "quiesce" => Some("the window was waiting to quiesce"),
                    "cross-process" => Some("the window was waiting on another process"),
                    "unknown" => Some("of an unknown kind"),
                    "other" => Some("of another kind"),
                    _ => hang,
                }
            }
            _ => {}
        }
    }
    let mut rows = Vec::new();
    if let Some(restart) = restart {
        rows.push(("Windows restart", restart));
    }
    match (fault, fast_fail) {
        (Some(fault), Some(fast_fail)) => rows.push(("Windows error record", format!("{fault}, {fast_fail}"))),
        (Some(fault), None) => rows.push(("Windows error record", fault)),
        (None, Some(fast_fail)) => rows.push(("Windows error record", fast_fail)),
        (None, None) => {}
    }
    if let Some(hang) = hang {
        rows.push(("Windows hang record", format!("ended as not responding, {hang}")));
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
        5 => "invalid argument to the C runtime",
        7 => "abort, by Rust or the C runtime",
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

    #[test]
    fn a_bugcheck_restart_names_its_code_from_either_record() {
        // Kernel-Power 41 alone: its code is decimal (278 is 0x116)
        let xml = system(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 278, 0)]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart bugcheck 116"));
        // the BugCheck record of WER, its dump's path left out
        let bugcheck = event(
            "Microsoft-Windows-WER-SystemErrorReporting",
            1001,
            "2026-11-16T10:04:00Z",
            r"<Data Name='param1'>0x0000001a (0x0000000000041792, 0xffffe0000c0e3000, 0x0000000000000000, 0x0000000000000000)</Data><Data Name='param2'>C:\Windows\MEMORY.DMP</Data><Data Name='param3'>id</Data>",
        );
        let xml = system(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 0, 0), bugcheck]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart bugcheck 1a"));
        let rows = rows("restart bugcheck 1a\n");
        assert_eq!(
            rows,
            [("Windows restart", "stopped on bugcheck 0x1A (MEMORY_MANAGEMENT)".to_owned())]
        );
        assert_eq!(rows_of("restart bugcheck 116"), "stopped on bugcheck 0x116 (VIDEO_TDR_FAILURE)");
        assert_eq!(rows_of("restart bugcheck 1d4"), "stopped on bugcheck 0x1D4");
    }

    fn rows_of(text: &str) -> String {
        rows(text).into_iter().map(|(_, value)| value).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn an_unclean_restart_without_a_bugcheck_says_whether_the_power_button_was_held() {
        let xml = system(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 0, 0)]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart unclean"));
        let xml = system(&[
            boot("2026-11-16T10:01:00Z"),
            power("2026-11-16T10:01:20Z", 0, 133_000_000_000_000_000),
        ]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart power-button"));
        assert!(rows_of("restart unclean").starts_with("unclean shutdown with no bugcheck code recorded (power loss"));
        assert!(rows_of("restart power-button").ends_with("after the power button was held"));
        // the order of older Windows, with no names
        let old = event(
            "Microsoft-Windows-Kernel-Power",
            41,
            "2026-11-16T10:01:20Z",
            "<Data>0</Data><Data>0x0</Data><Data>0x0</Data><Data>0x0</Data><Data>0x0</Data><Data>0</Data><Data>5</Data>",
        );
        let xml = system(&[boot("2026-11-16T10:01:00Z"), old]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart power-button"));
    }

    #[test]
    fn only_the_next_boots_records_tell_the_sessions_end() {
        // no start after the last sign of life: no restart to tell
        let xml = system(&[boot("2026-11-16T09:00:00Z"), power("2026-11-16T09:00:20Z", 278, 0)]);
        assert_eq!(restart_record(&xml, at(SEEN)), None);
        // no unclean-shutdown record at the next boot (Windows does not
        // always write one); the one of a boot after it is another
        // session's
        let xml = system(&[
            boot("2026-11-16T10:01:00Z"),
            boot("2026-11-16T10:05:00Z"),
            power("2026-11-16T10:05:20Z", 278, 0),
        ]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart unrecorded"));
        assert_eq!(rows_of("restart unrecorded"), "no shutdown record found at the next start");
        // past 15 minutes after the next start: not looked at
        let xml = system(&[boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:20:00Z", 278, 0)]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart unrecorded"));
        // a record from before the next boot is an earlier boot's
        let earlier = event(
            "Microsoft-Windows-WER-SystemErrorReporting",
            1001,
            "2026-11-16T10:00:01Z",
            "<Data Name='param1'>0x0000001a (0x0)</Data>",
        );
        let xml = system(&[earlier, boot("2026-11-16T10:01:00Z"), power("2026-11-16T10:01:20Z", 278, 0)]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart bugcheck 116"));
        // a start later than the report's restart window may follow another
        // end: nothing is told of it
        let xml = system(&[boot("2026-11-16T10:03:01Z"), power("2026-11-16T10:03:20Z", 278, 0)]);
        assert_eq!(restart_record(&xml, at(SEEN)), None);
        let xml = system(&[boot("2026-11-16T10:03:00Z"), power("2026-11-16T10:03:20Z", 278, 0)]);
        assert_eq!(restart_record(&xml, at(SEEN)).as_deref(), Some("restart bugcheck 116"));
        // another provider's 41 or 12 counts for nothing
        let xml = system(&[
            event("Other", 12, "2026-11-16T10:01:00Z", ""),
            event("Other", 41, "2026-11-16T10:01:20Z", "<Data Name='BugcheckCode'>278</Data>"),
        ]);
        assert_eq!(restart_record(&xml, at(SEEN)), None);
        assert_eq!(restart_record("<Events><Event>", at(SEEN)), None);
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
        let xml = format!("<Events>{}</Events>", events.concat());
        app_records(
            &xml,
            0x1ed0,
            (at(STARTED) + 11_644_473_600) * 10_000_000,
            "aurora-viewer.exe",
            at("2026-12-16T15:36:00Z"),
            at("2026-12-16T15:43:00Z"),
        )
    }

    #[test]
    fn the_sessions_application_error_gives_its_module_and_offset_never_a_path() {
        let records = app(&[app_error("0x1ed0", &filetime(STARTED))]);
        assert_eq!(records, ["fault c0000409 aurora-viewer.exe 0.9.15.50 9eb96c1"]);
        let row = rows_of(&records.join("\n"));
        assert_eq!(row, "0xC0000409 in aurora-viewer.exe 0.9.15.50 at +0x9eb96c1");
        assert!(!row.contains("Jane"));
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
            assert_eq!(records, ["fault c0000409 aurora-viewer.exe 0.9.15.50 9eb96c1", "fastfail 7"]);
        }
        let records = app(&[fault(), wer("BEX64", "aurora-viewer.exe", "c0000409", "00000007")]);
        assert_eq!(
            rows_of(&records.join("\n")),
            "0xC0000409 in aurora-viewer.exe 0.9.15.50 at +0x9eb96c1, fast fail code 7 (abort, by Rust or the C runtime)"
        );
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
        assert_eq!(records, ["fault c0000005 aurora-viewer.exe 0.9.15.50 9eb96c1"]);
        // a fast fail code alone is still checked when read back
        assert_eq!(rows_of("fastfail 2"), "fast fail code 2 (stack buffer overrun)");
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
        assert_eq!(app(&[hang("1ed0", "Top level window is idle")]), ["hang idle"]);
        assert_eq!(app(&[hang("1ed0", "Cross-process")]), ["hang cross-process"]);
        assert_eq!(app(&[hang("1ed0", "Something new")]), ["hang other"]);
        assert!(app(&[hang("1ed1", "Quiesce")]).is_empty());
        assert_eq!(
            rows_of("hang idle"),
            "ended as not responding, the top-level window was idle (took no message)"
        );
    }

    #[test]
    fn lines_of_another_shape_publish_nothing() {
        for line in [
            "restart bugcheck zz",
            "restart bugcheck 123456789",
            "restart soon",
            r"fault c0000409 C:\Users\Jane\x.dll 1 10",
            "fault c0000409 x.dll 1 10 extra",
            "fault c0000409 notes.txt 1 10",
            "fastfail seven",
            "hang Jane",
            "Jane Doe",
        ] {
            assert!(rows(line).is_empty(), "{line}");
        }
        // a version of another shape is left out, the rest stays
        assert_eq!(rows_of("fault c0000409 x.dll 1;2 ab"), "0xC0000409 in x.dll at +0xab");
    }
}
