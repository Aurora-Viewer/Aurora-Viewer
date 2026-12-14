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
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_COPYDATA};

    if !should_forward(url, false) {
        return false;
    }
    let Some(payload) = copy_data_payload(url) else {
        return false;
    };
    let Some(cb_data) = payload.cb_data() else {
        return false;
    };
    let class: Vec<u16> = WINDOW_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: the class name is NUL-terminated and outlives the call. A null
    // window name matches any title. FindWindowW only sees this session's
    // desktop; the session id is checked again below.
    let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() || !window_is_in_this_session(window_session(hwnd), current_session()) {
        return false;
    }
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
    // SAFETY: `hwnd` came from FindWindowW in this call, and `pid` outlives it.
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
    use super::{MAX_URL, SLURL_MESSAGE_TYPE, WINDOW_CLASS, copy_data_payload, should_forward, window_is_in_this_session};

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
        assert!(should_forward("secondlife://Ahern/1/2/3", false));
        assert!(should_forward(
            "secondlife:///app/agent/00000000-0000-0000-0000-000000000000/about",
            false
        ));
        assert!(should_forward("hop://grid.example:8002/Region/1/2/3", false));
        assert!(should_forward("x-grid-location-info://grid.example:8002/Region/1/2/3", false));
        assert!(should_forward("SECONDLIFE://Ahern/1/2/3", false));
        assert!(should_forward("Hop://grid.example/Region/1/2/3", false));
        assert!(!should_forward("secondlife://Ahern/1/2/3", true));
        assert!(!should_forward("hop://grid.example/Region/1/2/3", true));
        assert!(!should_forward("https://maps.secondlife.com/secondlife/Ahern/1/2/3", false));
        assert!(!should_forward("http://slurl.com/secondlife/Ahern/1/2/3", false));
        assert!(!should_forward("https://example.com", false));
        assert!(!should_forward("secondlife:Ahern", false));
        assert!(!should_forward("", false));
        assert!(!should_forward("secondlife://Ahern/\0/1", false));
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
    fn only_a_window_in_this_session_is_a_forward_target() {
        assert!(window_is_in_this_session(Some(2), Some(2)));
        assert!(!window_is_in_this_session(Some(1), Some(2)));
        assert!(!window_is_in_this_session(None, Some(2)));
        assert!(!window_is_in_this_session(Some(2), None));
    }
}
