// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.h
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llappviewerwin32.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llviewerwindow.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   llwindow/llwindowwin32.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A link no running Aurora accepts can still go to another Second Life
//! viewer already open in this Windows session.
//!
//! Port of LLAppViewerWin32::sendURLToOtherInstance
//! (indra/newview/llappviewerwin32.cpp, originally LGPL 2.1): FindWindow on
//! LLAppViewer::sWindowClass, which is "Second Life" in both Firestorm and
//! the Second Life viewer (indra/newview/llappviewer.h), then WM_COPYDATA.
//! dwData is SLURL_MESSAGE_TYPE (0). cbData is the URL's bytes plus the
//! terminating NUL, and lpData is those bytes. The other viewer reads that
//! in LLWindowWin32's WM_COPYDATA case (indra/llwindow/llwindowwin32.cpp) and
//! LLViewerWindow::handleDataCopy (indra/newview/llviewerwindow.cpp).
//!
//! Aurora is tried first. Only `secondlife://`, `hop://` and
//! `x-grid-location-info://` are forwarded, and only within `MAX_URL`.
//! The window class alone does not say which program owns the window, so
//! the windows of that class are walked and the link only goes to one whose
//! program is Firestorm or the Second Life viewer. `hop://` and
//! `x-grid-location-info://` only go to Firestorm, since the Second Life
//! viewer does not handle them and the link would be lost.
//! Firestorm's sender uses SendMessage and waits for the window procedure.
//! A frozen viewer must not hold this launch, so the wait stops after a few
//! seconds and Aurora starts instead.

#[cfg(any(windows, test))]
use super::MAX_URL;

/// `LLAppViewer::sWindowClass` (indra/newview/llappviewer.h).
#[cfg(any(windows, test))]
pub(super) const WINDOW_CLASS: &str = "Second Life";

/// `SLURL_MESSAGE_TYPE` in sendURLToOtherInstance and handleDataCopy.
#[cfg(any(windows, test))]
pub(super) const SLURL_MESSAGE_TYPE: usize = 0;

/// Schemes the link handler registers and this handoff may pass on.
#[cfg(any(windows, test))]
const SCHEMES: [&str; 3] = ["secondlife://", "hop://", "x-grid-location-info://"];

/// Which viewer owns the window, told from its program's file name.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewerKind {
    Firestorm,
    SecondLife,
}

/// How long a running viewer may take to accept the message. Past it, this
/// launch starts Aurora with the link.
#[cfg(windows)]
const FORWARD_TIMEOUT_MS: u32 = 5_000;

/// NUL-terminated URL bytes for `COPYDATASTRUCT`, with `dwData` 0.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct CopyPayload {
    pub dw_data: usize,
    pub bytes: Vec<u8>,
}

#[cfg(any(windows, test))]
impl CopyPayload {
    pub fn cb_data(&self) -> Option<u32> {
        u32::try_from(self.bytes.len()).ok()
    }
}

/// Whether this link may be given to another viewer. A running Aurora wins,
/// so `aurora_accepted` refuses the forward. An empty link, one past
/// `MAX_URL`, one with an interior NUL, and any other scheme stay here.
#[cfg(any(windows, test))]
pub(super) fn should_forward(url: &str, aurora_accepted: bool) -> bool {
    !aurora_accepted && forwardable(url)
}

#[cfg(any(windows, test))]
fn forwardable(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_URL || url.as_bytes().contains(&0) {
        return false;
    }
    let bytes = url.as_bytes();
    SCHEMES.iter().any(|scheme| {
        let scheme = scheme.as_bytes();
        bytes.len() >= scheme.len() && bytes[..scheme.len()].eq_ignore_ascii_case(scheme)
    })
}

/// Builds the copy-data body Firestorm and the Second Life viewer send:
/// the URL bytes and a trailing NUL. None when [`should_forward`] would
/// refuse the link even with no Aurora running.
#[cfg(any(windows, test))]
pub(super) fn copy_data_payload(url: &str) -> Option<CopyPayload> {
    if !forwardable(url) {
        return None;
    }
    let mut bytes = Vec::with_capacity(url.len() + 1);
    bytes.extend_from_slice(url.as_bytes());
    bytes.push(0);
    Some(CopyPayload {
        dw_data: SLURL_MESSAGE_TYPE,
        bytes,
    })
}

/// The viewer a program file name belongs to. Firestorm's Windows programs
/// are named like `Firestorm-Releasex64.exe` or `FirestormOS-Release.exe`,
/// the Second Life viewer's `SecondLifeViewer.exe`. Anything else is not a
/// known viewer, and the link stays with this launch.
#[cfg(any(windows, test))]
pub(super) fn viewer_kind_from_exe(path: &str) -> Option<ViewerKind> {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
    let stem = name.strip_suffix(".exe")?;
    if stem == "secondlifeviewer" {
        Some(ViewerKind::SecondLife)
    } else if stem.starts_with("firestorm") {
        Some(ViewerKind::Firestorm)
    } else {
        None
    }
}

/// Whether this viewer handles this kind of link. The Second Life viewer
/// leaves `hop://` invalid and does not take `x-grid-location-info://`
/// from another program, so those only go to Firestorm.
#[cfg(any(windows, test))]
pub(super) fn viewer_handles(kind: ViewerKind, url: &str) -> bool {
    let bytes = url.as_bytes();
    let starts = |scheme: &str| {
        let scheme = scheme.as_bytes();
        bytes.len() >= scheme.len() && bytes[..scheme.len()].eq_ignore_ascii_case(scheme)
    };
    if starts("secondlife://") {
        return true;
    }
    kind == ViewerKind::Firestorm && (starts("hop://") || starts("x-grid-location-info://"))
}

/// The window's session must be this process's. A missing id is not a match.
#[cfg(any(windows, test))]
pub(super) fn window_is_in_this_session(window_session: Option<u32>, our_session: Option<u32>) -> bool {
    matches!((window_session, our_session), (Some(window), Some(ours)) if window == ours)
}

/// FindWindow + WM_COPYDATA to a viewer of this session. False when none is
/// there, the link is not one this handoff forwards, or the message is not
/// delivered (this process then starts).
#[cfg(windows)]
pub(in crate::slurl_handoff) fn forward_to_running_viewer(url: &str) -> bool {
    use std::ffi::c_void;
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_COPYDATA};

    if !should_forward(url, false) {
        return false;
    }
    let Some(payload) = copy_data_payload(url) else {
        return false;
    };
    let Some(cb_data) = payload.cb_data() else {
        return false;
    };
    let Some(hwnd) = find_viewer_window(url) else {
        return false;
    };
    let mut bytes = payload.bytes;
    let mut copy = COPYDATASTRUCT {
        dwData: payload.dw_data,
        cbData: cb_data,
        lpData: bytes.as_mut_ptr().cast::<c_void>(),
    };
    // SAFETY: `copy` and `bytes` stay alive for the call. WM_COPYDATA copies
    // `cbData` bytes into the other process. NULL result is allowed. The
    // timeout is SMTO_ABORTIFHUNG | SMTO_BLOCK so a frozen window procedure
    // does not keep this launch waiting, and this thread does not dispatch
    // its own messages while it waits. A delivered message counts, whatever
    // the window procedure returns (handleDataCopy returns 0).
    let delivered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            (&raw mut copy).cast::<c_void>() as isize,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            FORWARD_TIMEOUT_MS,
            std::ptr::null_mut(),
        )
    };
    if delivered == 0 {
        eprintln!("startup links: the running viewer did not take the link");
        return false;
    }
    eprintln!("startup links: passed to the running viewer");
    true
}

/// The first top-level window of class "Second Life" in this session whose
/// program is Firestorm or the Second Life viewer and which handles this
/// link. None when there is no such window.
#[cfg(windows)]
fn find_viewer_window(url: &str) -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW;
    let class: Vec<u16> = WINDOW_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    let ours = current_session();
    let mut after = std::ptr::null_mut();
    loop {
        // SAFETY: the class name is NUL-terminated and outlives the call. A
        // null parent walks the top-level windows, a null title matches any
        // title, and `after` is null or a window this loop found. Only this
        // session's desktop is seen; the session id is checked again below.
        let hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), after, class.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            return None;
        }
        after = hwnd;
        if !window_is_in_this_session(window_session(hwnd), ours) {
            continue;
        }
        let Some(kind) = window_program(hwnd).as_deref().and_then(viewer_kind_from_exe) else {
            continue;
        };
        if viewer_handles(kind, url) {
            return Some(hwnd);
        }
    }
}

/// The full path of the program that owns the window, if it can be read.
#[cfg(windows)]
fn window_program(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut pid = 0u32;
    // SAFETY: `hwnd` came from FindWindowExW, and `pid` outlives the call.
    if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 || pid == 0 {
        return None;
    }
    // SAFETY: asks only to query the process; a null handle means refused.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `handle` is open, `buf` holds `len` UTF-16 units, and `len` is
    // updated with the count written. The handle is closed right after.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
    // SAFETY: `handle` was opened above and is not used after this.
    unsafe { CloseHandle(handle) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

#[cfg(windows)]
fn current_session() -> Option<u32> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut session = 0u32;
    // SAFETY: a valid pointer to a u32 the call fills. Failure means this
    // launch starts Aurora rather than guessing a session.
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    (ok != 0).then_some(session)
}

#[cfg(windows)]
fn window_session(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<u32> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut pid = 0u32;
    // SAFETY: `hwnd` came from FindWindowExW in this call, and `pid` outlives it.
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    // SAFETY: no pointer. Skips a window of this process, which has not
    // created one yet at the handoff.
    if thread == 0 || pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    let mut session = 0u32;
    // SAFETY: `pid` is the window's process, and `session` is a valid out pointer.
    let ok = unsafe { ProcessIdToSessionId(pid, &mut session) };
    (ok != 0).then_some(session)
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_URL, SLURL_MESSAGE_TYPE, ViewerKind, WINDOW_CLASS, copy_data_payload, should_forward, viewer_handles, viewer_kind_from_exe,
        window_is_in_this_session,
    };

    #[test]
    fn the_copy_data_payload_is_a_nul_terminated_url_with_the_slurl_id() {
        let url = "secondlife://Test%20Region/128/128/20";
        let payload = copy_data_payload(url).expect("a secondlife link");
        assert_eq!(WINDOW_CLASS, "Second Life");
        assert_eq!(SLURL_MESSAGE_TYPE, 0);
        assert_eq!(payload.dw_data, 0);
        let mut expected = url.as_bytes().to_vec();
        expected.push(0);
        assert_eq!(payload.bytes, expected);
        assert_eq!(payload.cb_data(), Some(u32::try_from(url.len() + 1).unwrap()));
    }

    #[test]
    fn a_non_ascii_region_is_counted_in_bytes() {
        let url = "hop://grid.example/Région/1/2/3";
        let payload = copy_data_payload(url).expect("a hop link");
        assert!(url.chars().count() < url.len());
        assert_eq!(payload.bytes.len(), url.len() + 1);
        assert_eq!(payload.bytes.last(), Some(&0));
        assert_eq!(&payload.bytes[..url.len()], url.as_bytes());
    }

    #[test]
    fn a_running_aurora_wins_and_only_the_three_schemes_forward() {
        assert!(should_forward("secondlife://Region/1/2/3", false));
        assert!(should_forward(
            "secondlife:///app/agent/00000000-0000-0000-0000-000000000000/about",
            false
        ));
        assert!(should_forward("hop://grid.example:8002/Region/1/2/3", false));
        assert!(should_forward("x-grid-location-info://grid.example:8002/Region/1/2/3", false));
        assert!(should_forward("SECONDLIFE://Region/1/2/3", false));
        assert!(should_forward("Hop://grid.example/Region/1/2/3", false));
        assert!(!should_forward("secondlife://Region/1/2/3", true));
        assert!(!should_forward("hop://grid.example/Region/1/2/3", true));
        assert!(!should_forward("https://maps.secondlife.com/secondlife/Region/1/2/3", false));
        assert!(!should_forward("http://slurl.com/secondlife/Region/1/2/3", false));
        assert!(!should_forward("https://example.com", false));
        assert!(!should_forward("secondlife:Region", false));
        assert!(!should_forward("", false));
        assert!(!should_forward("secondlife://Region/\0/1", false));
    }

    #[test]
    fn the_length_bound_is_max_url_including_the_longest_accepted_link() {
        let scheme = "x-grid-location-info://";
        let at_limit = format!("{scheme}{}", "a".repeat(MAX_URL - scheme.len()));
        assert_eq!(at_limit.len(), MAX_URL);
        assert!(should_forward(&at_limit, false));
        assert_eq!(copy_data_payload(&at_limit).expect("at the bound").bytes.len(), MAX_URL + 1);
        assert!(!should_forward(&format!("{at_limit}b"), false));
        assert!(copy_data_payload(&format!("secondlife://{}", "x".repeat(MAX_URL))).is_none());
    }

    #[test]
    fn only_firestorm_or_the_second_life_viewer_is_a_known_viewer() {
        assert_eq!(
            viewer_kind_from_exe(r"C:\Program Files\Firestorm-Releasex64\Firestorm-Releasex64.exe"),
            Some(ViewerKind::Firestorm)
        );
        assert_eq!(
            viewer_kind_from_exe(r"D:\Apps\FirestormOS-Release.exe"),
            Some(ViewerKind::Firestorm)
        );
        assert_eq!(
            viewer_kind_from_exe(r"C:\Program Files\SecondLifeViewer\SecondLifeViewer.exe"),
            Some(ViewerKind::SecondLife)
        );
        assert_eq!(viewer_kind_from_exe(r"c:\sl\secondlifeviewer.EXE"), Some(ViewerKind::SecondLife));
        assert_eq!(viewer_kind_from_exe(r"C:\Tools\notepad.exe"), None);
        assert_eq!(viewer_kind_from_exe(r"C:\Tools\SecondLifeViewer"), None);
        assert_eq!(viewer_kind_from_exe(""), None);
    }

    #[test]
    fn hypergrid_links_only_go_to_firestorm() {
        assert!(viewer_handles(ViewerKind::SecondLife, "secondlife://Region/1/2/3"));
        assert!(viewer_handles(ViewerKind::SecondLife, "SECONDLIFE://Region/1/2/3"));
        assert!(viewer_handles(ViewerKind::Firestorm, "secondlife://Region/1/2/3"));
        assert!(!viewer_handles(ViewerKind::SecondLife, "hop://grid.example:8002/Region/1/2/3"));
        assert!(!viewer_handles(
            ViewerKind::SecondLife,
            "x-grid-location-info://grid.example/Region/1/2/3"
        ));
        assert!(viewer_handles(ViewerKind::Firestorm, "hop://grid.example:8002/Region/1/2/3"));
        assert!(viewer_handles(
            ViewerKind::Firestorm,
            "x-grid-location-info://grid.example/Region/1/2/3"
        ));
        assert!(!viewer_handles(ViewerKind::Firestorm, "https://example.com"));
    }

    #[test]
    fn only_a_window_in_this_session_is_a_forward_target() {
        assert!(window_is_in_this_session(Some(2), Some(2)));
        assert!(!window_is_in_this_session(Some(1), Some(2)));
        assert!(!window_is_in_this_session(None, Some(2)));
        assert!(!window_is_in_this_session(Some(2), None));
    }
}
