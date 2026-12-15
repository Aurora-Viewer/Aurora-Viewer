// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llwindow/llwindow.cpp, llwindow/llwindowwin32.cpp,
//   llwindow/llwindowsdl.cpp, llwindow/llwindowmacosx.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Files, folders and web links handed to the system's programs: the file
//! manager, the photo viewer, the external script editor, the web browser.
//! The program (`xdg-open`, `open`, `explorer`, the editor) is waited for on
//! a thread of its own: a child nobody waits for stays a zombie process on
//! Unix until the viewer exits, one per click.
//!
//! Web links (`open_url`) go to the system the way LLWindow::spawnWebBrowser
//! hands them over in the Second Life viewer, Firestorm and Alchemy alike:
//! ShellExecuteEx "open" on Windows (llwindowwin32.cpp), the URL handler of
//! LaunchServices on macOS (llwindowmacosx.cpp), `xdg-open` elsewhere
//! (SDL_OpenURL, llwindowsdl.cpp). egui's own path (the `webbrowser` crate)
//! runs the browser's command line read from the registry itself, the link
//! only in place of a `%0` or `%1`: a browser registered otherwise (DuckDuckGo
//! in issues #2885 and #5558) opened an empty tab. ShellExecuteEx lets
//! Windows start the handler, a packaged one included.

use std::path::Path;
use std::process::Command;

/// Starts `command` without waiting for it.
pub fn spawn(command: &mut Command) -> std::io::Result<()> {
    spawn_waited(command).map(|_| ())
}

/// The child's process id.
fn spawn_waited(command: &mut Command) -> std::io::Result<u32> {
    let mut child = command.spawn()?;
    let id = child.id();
    let reaper = std::thread::Builder::new().name("aurora-open-wait".into()).spawn(move || {
        let _ = child.wait();
    });
    if let Err(e) = reaper {
        // the child already runs; only its exit status stays unread
        log::warn!("open: no thread to wait for the launcher ({e})");
    }
    Ok(id)
}

/// Opens a file or a folder with the system's program for it.
pub fn open(path: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    spawn(Command::new(program).arg(path))
}

/// Hands a web link to the system's browser, without waiting for it. Only
/// an http(s) link leaves (LLWindow's gURLProtocolWhitelist, narrowed as
/// `link_trust::refused_scheme`): anything else could start a local program.
pub fn open_url(url: &str) {
    let url = url.trim();
    if let Some(scheme) = crate::link_trust::refused_scheme(url) {
        log::warn!("open: link not handed to the system, the {scheme} scheme is not a web page");
        return;
    }
    if let Err(e) = launch_url(url) {
        log::warn!("open: the system browser could not be started ({e})");
    }
}

/// ShellExecuteEx "open" (LLWindowWin32::spawnWebBrowser): Windows chooses
/// the program, a packaged browser included. On a thread of its own, which
/// initialises COM as ShellExecuteEx asks, and waits for the hand-over to
/// finish before it exits (SEE_MASK_NOASYNC): the frame never waits for it.
#[cfg(windows)]
fn launch_url(url: &str) -> std::io::Result<()> {
    let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    std::thread::Builder::new().name("aurora-open-url".into()).spawn(move || {
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
        use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: COM is initialised on this thread, which owns no other
        // COM state; the matching CoUninitialize follows a success only.
        let com = unsafe { CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            lpVerb: verb.as_ptr(),
            lpFile: wide.as_ptr(),
            nShow: SW_SHOWNORMAL,
            ..Default::default()
        };
        // SAFETY: `info` is a SHELLEXECUTEINFOW of the size it declares; its
        // verb and file are NUL-terminated UTF-16 strings alive for the call.
        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok == 0 {
            log::warn!(
                "open: the system browser could not be started ({})",
                std::io::Error::last_os_error()
            );
        }
        if com >= 0 {
            // SAFETY: pairs the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    })?;
    Ok(())
}

/// The URL handler of LaunchServices (LLWindowMacOSX::spawnWebBrowser's
/// LSOpenCFURLRef), through `open`.
#[cfg(target_os = "macos")]
fn launch_url(url: &str) -> std::io::Result<()> {
    spawn(Command::new("open").arg(url))
}

/// `xdg-open`, as SDL_OpenURL (LLWindowSDL::spawnWebBrowser), then GLib's
/// `gio open` where `xdg-utils` is not installed (docs/LINUX.md does not
/// require it), as egui-winit's `webbrowser` fell back to it before.
#[cfg(all(unix, not(target_os = "macos")))]
fn launch_url(url: &str) -> std::io::Result<()> {
    launch_first(UNIX_URL_LAUNCHERS, url, |program, args, url| {
        spawn(Command::new(program).args(args).arg(url))
    })
}

/// The programs that hand a link to the desktop's browser on Linux and the
/// BSDs, tried in this order while one is not installed.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
const UNIX_URL_LAUNCHERS: &[&[&str]] = &[&["xdg-open"], &["gio", "open"]];

/// Runs the first of `launchers` (a program and its arguments, the link
/// last) that is installed: only a missing program (`NotFound`) moves on to
/// the next; any other result, success or failure, is the answer.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn launch_first(launchers: &[&[&str]], url: &str, mut run: impl FnMut(&str, &[&str], &str) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, "no program to open links is installed");
    for launcher in launchers {
        let Some((program, args)) = launcher.split_first() else {
            continue;
        };
        match run(program, args, url) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => last = e,
            other => return other,
        }
    }
    Err(last)
}

/// Takes the links egui asks the system to open out of a frame's commands
/// and hands each to [`open_url`], instead of egui-winit's `webbrowser`.
pub fn take_open_urls(commands: &mut Vec<egui::OutputCommand>) -> Vec<String> {
    let mut urls = Vec::new();
    commands.retain(|command| match command {
        egui::OutputCommand::OpenUrl(open) => {
            urls.push(open.url.clone());
            false
        }
        _ => true,
    });
    urls
}

#[cfg(test)]
mod url_tests {
    #[test]
    fn the_links_leave_the_frame_and_the_rest_stays() {
        let mut commands = vec![
            egui::OutputCommand::CopyText("kept".into()),
            egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab("https://example.org/a?b=1&c=2")),
            egui::OutputCommand::OpenUrl(egui::OpenUrl::same_tab("http://example.org/")),
        ];
        let urls = super::take_open_urls(&mut commands);
        assert_eq!(urls, ["https://example.org/a?b=1&c=2", "http://example.org/"]);
        assert!(matches!(commands.as_slice(), [egui::OutputCommand::CopyText(text)] if text == "kept"));
        assert!(super::take_open_urls(&mut commands).is_empty());
    }

    /// The viewer's frame takes the links out last, just before egui-winit
    /// handles what is left: a link queued after it (Open media's) would
    /// reach egui-winit's `webbrowser` again.
    #[test]
    fn the_frame_takes_the_links_after_every_one_it_queues() {
        let app = include_str!("app.rs");
        let take = app
            .find("take_open_urls(&mut full.platform_output.commands)")
            .expect("the frame takes its links");
        let handle = app
            .find("handle_platform_output_with_event_loop(&gfx.window")
            .expect("the frame hands its output to egui-winit");
        assert!(take < handle);
        assert!(
            !app[take..handle].contains("OutputCommand::OpenUrl("),
            "a link queued after the take"
        );
        assert!(!app[take..handle].contains("ctx.open_url("), "a link queued after the take");
    }

    /// Linux and the BSDs: `xdg-open` first; `gio open` only when `xdg-open`
    /// is not installed. A launcher that exists but fails is the answer: the
    /// link is not handed to a second program.
    #[test]
    fn a_missing_xdg_open_falls_back_to_gio_open() {
        use std::io::{Error, ErrorKind};
        let url = "https://example.org/";
        let run = |installed: &'static [&'static str], fails: bool| {
            let mut tried = Vec::new();
            let result = super::launch_first(super::UNIX_URL_LAUNCHERS, url, |program, args, link| {
                tried.push(
                    std::iter::once(program)
                        .chain(args.iter().copied())
                        .chain([link])
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                if !installed.contains(&program) {
                    Err(Error::new(ErrorKind::NotFound, "not installed"))
                } else if fails {
                    Err(Error::other("launch failed"))
                } else {
                    Ok(())
                }
            });
            (result, tried)
        };

        let (result, tried) = run(&["xdg-open", "gio"], false);
        assert!(result.is_ok());
        assert_eq!(tried, ["xdg-open https://example.org/"]);

        let (result, tried) = run(&["gio"], false);
        assert!(result.is_ok());
        assert_eq!(tried, ["xdg-open https://example.org/", "gio open https://example.org/"]);

        let (result, tried) = run(&["xdg-open", "gio"], true);
        assert_eq!(result.map_err(|e| e.kind()), Err(ErrorKind::Other));
        assert_eq!(tried, ["xdg-open https://example.org/"]);

        let (result, tried) = run(&[], false);
        assert_eq!(result.map_err(|e| e.kind()), Err(ErrorKind::NotFound));
        assert_eq!(tried.len(), 2);
    }

    /// Nothing but a web page reaches the system: a file path, a program's
    /// scheme or a script never start anything (the launcher is not run).
    #[test]
    fn only_web_links_are_handed_to_the_system() {
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            "C:\\Windows\\System32\\calc.exe",
            "javascript:alert(1)",
            "ms-settings:",
            "secondlife:///app/agent/00000000-0000-0000-0000-000000000000/about",
            "",
        ] {
            assert!(crate::link_trust::refused_scheme(url.trim()).is_some(), "{url}");
            // (refused before any launcher: nothing to observe but the log)
            super::open_url(url);
        }
        for url in ["https://example.org/", "HTTP://example.org/x", " https://example.org/ "] {
            assert!(crate::link_trust::refused_scheme(url.trim()).is_none(), "{url}");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    /// Once the launcher exits it is waited for: its process entry goes
    /// (a zombie keeps one, in state Z, until the viewer exits).
    #[test]
    fn launcher_is_waited_for() {
        let id = super::spawn_waited(&mut std::process::Command::new("true")).expect("true runs");
        let stat = format!("/proc/{id}/stat");
        let start = std::time::Instant::now();
        while let Ok(text) = std::fs::read_to_string(&stat) {
            let state = text.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next());
            assert!(start.elapsed() < std::time::Duration::from_secs(5), "still there, state {state:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
