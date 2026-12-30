// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llwindow/llwindow.cpp, llwindow/llwindowwin32.cpp,
//   llwindow/llwindowsdl.cpp, llwindow/llwindowmacosx.cpp, newview/llweb.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Richard Nelson (EXT-3258, asynchronous browser launch in
//     all three platform implementations; reviewed by Callum), Maestro Linden
//     (MAINT-536 and MAINT-1913, URL scheme filtering in llwindow.cpp and
//     llwindowsdl.cpp; reviewed by Callum), and Rye (wide-character URL
//     conversion in llwindowwin32.cpp and SDL3 browser launch in
//     llwindowsdl.cpp)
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
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Starts `command` without waiting for it.
pub fn spawn(command: &mut Command) -> std::io::Result<()> {
    // (the exit status says nothing here: Explorer ends with 1 when it works)
    spawn_waited(command, |_| ()).map(|_| ())
}

/// Starts a link's launcher (`xdg-open`, `open`, a browser) without waiting for it. One
/// that starts, then fails (no default browser set) is only known by its
/// exit status: the log says so, without the link.
#[cfg(unix)]
fn spawn_launcher(command: &mut Command) -> std::io::Result<()> {
    spawn_waited(command, |status| {
        if !status.success() {
            log::warn!("open: the link's launcher ended with an error ({status})");
        }
    })
    .map(|_| ())
}

/// The child's process id; `ended` gets its exit status, on the thread that
/// waits for it.
fn spawn_waited(command: &mut Command, ended: impl FnOnce(ExitStatus) + Send + 'static) -> std::io::Result<u32> {
    let mut child = aurora_child::spawn(command)?;
    let id = child.id();
    let reaper = std::thread::Builder::new().name("aurora-open-wait".into()).spawn(move || {
        if let Ok(status) = child.wait() {
            ended(status);
        }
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
/// It leaves escaped, whatever a script wrote in it ([`escaped`]).
pub fn open_url(url: &str) {
    let url = url.trim();
    if let Some(scheme) = crate::link_trust::refused_scheme(url) {
        log::warn!("open: link not handed to the system, the {scheme} scheme is not a web page");
        return;
    }
    let Some(url) = escaped(url) else {
        log::warn!("open: link not handed to the system, it is not a valid address");
        return;
    };
    if let Err(e) = launch_url(&url) {
        log::warn!("open: the system browser could not be started ({e})");
    }
}

/// The address as a browser reads it, its spaces, quotes and non-ASCII
/// characters escaped, or none when it is not an address. The Second Life
/// viewer escapes the link too before it leaves (LLWeb::loadURLExternal,
/// LLWeb::escapeURL, indra/newview/llweb.cpp).
fn escaped(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok().map(String::from)
}

/// The links whose hand-over to the system has not ended: [`launch_url`] on
/// Windows and on Linux (a program once started outlives the viewer).
static HANDING_OVER: AtomicUsize = AtomicUsize::new(0);

/// Waits, `limit` at most, for the links just clicked to reach the system:
/// before a process that ends with its window (the crash window).
pub fn wait_for_links(limit: Duration) {
    let end = Instant::now() + limit;
    while HANDING_OVER.load(Ordering::Acquire) > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// ShellExecuteEx "open" (LLWindowWin32::spawnWebBrowser): Windows chooses
/// the program, a packaged browser included. On a thread of its own, which
/// initialises COM as ShellExecuteEx asks, and waits for the hand-over to
/// finish before it exits (SEE_MASK_NOASYNC): the frame never waits for it.
#[cfg(windows)]
fn launch_url(url: &str) -> std::io::Result<()> {
    let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    HANDING_OVER.fetch_add(1, Ordering::AcqRel);
    let started = std::thread::Builder::new().name("aurora-open-url".into()).spawn(move || {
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
        HANDING_OVER.fetch_sub(1, Ordering::AcqRel);
    });
    if let Err(e) = started {
        HANDING_OVER.fetch_sub(1, Ordering::AcqRel);
        return Err(e);
    }
    Ok(())
}

/// The URL handler of LaunchServices (LLWindowMacOSX::spawnWebBrowser's
/// LSOpenCFURLRef), through `open`.
#[cfg(target_os = "macos")]
fn launch_url(url: &str) -> std::io::Result<()> {
    spawn_launcher(Command::new("open").arg(url))
}

/// `xdg-open`, as SDL_OpenURL (LLWindowSDL::spawnWebBrowser); xdg-open
/// itself follows `BROWSER` on a desktop it does not know. Where xdg-open is
/// not installed (docs/LINUX.md does not ask for xdg-utils), the reference
/// viewers open nothing; Aurora's links had GLib's `gio open` and `BROWSER`
/// before (the `webbrowser` crate), so a minimal desktop keeps its browser
/// ([`open_without_xdg`]). On a thread of its own: starting a program can wait
/// for another one being started (`aurora_child`), and `gio` is waited for;
/// the frame waits for neither.
#[cfg(all(unix, not(target_os = "macos")))]
fn launch_url(url: &str) -> std::io::Result<()> {
    let url = url.to_owned();
    HANDING_OVER.fetch_add(1, Ordering::AcqRel);
    let started = std::thread::Builder::new().name("aurora-open-url".into()).spawn(move || {
        let opened = match spawn_launcher(Command::new("xdg-open").arg(&url)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let browser = std::env::var("BROWSER").unwrap_or_default();
                open_without_xdg(&url, &browser, |program, args, wait| {
                    let mut command = Command::new(program);
                    command.args(args);
                    if !wait {
                        return spawn_launcher(&mut command);
                    }
                    let status = aurora_child::status(&mut command)?;
                    if status.success() {
                        Ok(())
                    } else {
                        Err(std::io::Error::other(status.to_string()))
                    }
                })
            }
            other => other,
        };
        if let Err(e) = opened {
            log::warn!("open: the system browser could not be started ({e})");
        }
        HANDING_OVER.fetch_sub(1, Ordering::AcqRel);
    });
    if let Err(e) = started {
        HANDING_OVER.fetch_sub(1, Ordering::AcqRel);
        return Err(e);
    }
    Ok(())
}

/// Without `xdg-open`: `gio open`, then the browsers `BROWSER` names, in
/// turn. `run` starts a program with its arguments, and waits for its exit
/// status when its last argument says so: `gio` hands the link over and
/// ends at once, and fails where no browser is set for links, often the case
/// of a desktop that relies on `BROWSER`; a browser runs until it is closed.
/// The next one after any that cannot start or fails, the last error when
/// none is left. The log never names a `BROWSER` program: a `%s` in its first
/// word makes the link a part of it.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn open_without_xdg(url: &str, browser: &str, mut run: impl FnMut(&str, &[String], bool) -> std::io::Result<()>) -> std::io::Result<()> {
    let gio = ("gio", "gio".to_owned(), vec!["open".to_owned(), url.to_owned()], true);
    let browsers = browser_commands(browser, url)
        .into_iter()
        .map(|(program, args)| ("a browser of BROWSER", program, args, false));
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for (name, program, args, wait) in std::iter::once(gio).chain(browsers) {
        match run(&program, &args, wait) {
            Ok(()) => return Ok(()),
            Err(e) => {
                log::warn!("open: {name} did not open the link ({e})");
                last = e;
            }
        }
    }
    Err(last)
}

/// The commands of a `BROWSER` value: browsers separated by `:`, each a
/// program and its arguments split on spaces, the link in place of a `%s`
/// or after them, `%c` read as `:` and `%%` as `%` (the convention the
/// `webbrowser` crate followed). The link is always one argument of its
/// own, never parsed as part of the command line, and no shell runs it.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn browser_commands(browser: &str, url: &str) -> Vec<(String, Vec<String>)> {
    browser
        .split(':')
        .filter_map(|entry| {
            let mut words = entry.split_whitespace();
            let program = expand_browser_word(words.next()?, url).0;
            let mut placed = false;
            let mut args: Vec<String> = words
                .map(|word| {
                    let (arg, has_link) = expand_browser_word(word, url);
                    placed |= has_link;
                    arg
                })
                .collect();
            if !placed {
                args.push(url.to_owned());
            }
            Some((program, args))
        })
        .collect()
}

/// One word of a `BROWSER` entry with its `%s`, `%c` and `%%` expanded, in
/// one pass from left to right (the link's own text is never read again),
/// and whether the link went into it. An unknown `%` code stays as it is.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn expand_browser_word(word: &str, url: &str) -> (String, bool) {
    let mut out = String::with_capacity(word.len());
    let mut has_link = false;
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.clone().next() {
            Some('s') => {
                chars.next();
                out.push_str(url);
                has_link = true;
            }
            Some('c') => {
                chars.next();
                out.push(':');
            }
            Some('%') => {
                chars.next();
                out.push('%');
            }
            _ => out.push('%'),
        }
    }
    (out, has_link)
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

    /// A link a script wrote badly leaves as one well-formed address, or
    /// not at all.
    #[test]
    fn links_leave_escaped() {
        for (url, sent) in [
            ("https://example.org/a b?q=c d", "https://example.org/a%20b?q=c%20d"),
            ("https://example.org/\"x\"?q=\"y\"", "https://example.org/%22x%22?q=%22y%22"),
            ("https://example.org/é?q=日", "https://example.org/%C3%A9?q=%E6%97%A5"),
            // what is escaped already is not escaped again
            ("https://example.org/a%20b?q=%22#top", "https://example.org/a%20b?q=%22#top"),
        ] {
            assert_eq!(super::escaped(url).as_deref(), Some(sent), "{url}");
        }
        for url in ["https://", "http://exa mple.org/", "https://example.org:port/"] {
            assert_eq!(super::escaped(url), None, "{url}");
        }
    }

    /// `BROWSER` names browsers in turn, the link in place of `%s` or last,
    /// always one argument even when it holds spaces or a `:`.
    #[test]
    fn browser_names_its_browsers_with_the_link_as_one_argument() {
        let url = "https://example.org/a b?c=1&d=%s";
        let commands = super::browser_commands("firefox:: chromium --new-window %s :lynx", url);
        let owned = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            commands,
            [
                ("firefox".to_owned(), owned(&[url])),
                ("chromium".to_owned(), owned(&["--new-window", url])),
                ("lynx".to_owned(), owned(&[url])),
            ]
        );
        assert!(super::browser_commands("", url).is_empty());
        assert!(super::browser_commands(" : ", url).is_empty());
    }

    /// Without `xdg-open`: `gio open`, waited for, then `BROWSER`'s browsers,
    /// also when `gio` is there but knows no browser.
    #[test]
    fn without_xdg_open_gio_then_browser_get_the_link() {
        use std::io::{Error, ErrorKind};
        let url = "https://example.org/";
        let run = |working: &[&str], browser: &str| {
            let mut tried = Vec::new();
            let result = super::open_without_xdg(url, browser, |program, args, wait| {
                assert_eq!(args.last().map(String::as_str), Some(url));
                assert_eq!(wait, program == "gio", "{program}");
                tried.push(program.to_owned());
                if working.contains(&program) {
                    Ok(())
                } else if program == "gio" {
                    Err(Error::other("exit status: 2"))
                } else {
                    Err(ErrorKind::NotFound.into())
                }
            });
            (result.map_err(|e| e.kind()), tried.join(" "))
        };
        assert_eq!(run(&["gio", "firefox"], "firefox"), (Ok(()), "gio".into()));
        assert_eq!(run(&["firefox"], "absent:firefox"), (Ok(()), "gio absent firefox".into()));
        assert_eq!(run(&[], "firefox"), (Err(ErrorKind::NotFound), "gio firefox".into()));
        assert_eq!(run(&[], ""), (Err(ErrorKind::Other), "gio".into()));
    }

    /// A launcher that starts, then fails gives its exit status to who
    /// started it, which logs it for a link.
    #[test]
    fn a_launcher_reports_how_it_ended() {
        let shell = if cfg!(windows) { ["cmd", "/c"] } else { ["sh", "-c"] };
        for code in [0, 3] {
            let (ended, status) = std::sync::mpsc::channel();
            let mut command = std::process::Command::new(shell[0]);
            command.arg(shell[1]).arg(format!("exit {code}"));
            super::spawn_waited(&mut command, move |status| {
                let _ = ended.send((status.success(), status.code()));
            })
            .expect("the shell runs");
            assert_eq!(status.recv_timeout(std::time::Duration::from_secs(60)), Ok((code == 0, Some(code))));
        }
    }

    /// `%c` is a `:` and `%%` a `%` in a `BROWSER` word; the link's own `%`
    /// codes are never expanded; an unknown code stays as it is.
    #[test]
    fn browser_codes_are_expanded_once_from_left_to_right() {
        let url = "https://example.org/?q=%s%c%%";
        let commands = super::browser_commands("chromium --proxy-server=socks5%c//127.0.0.1%c1080 --x=100%% %d", url);
        let owned = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            commands,
            [(
                "chromium".to_owned(),
                owned(&["--proxy-server=socks5://127.0.0.1:1080", "--x=100%", "%d", url])
            )]
        );
        assert_eq!(super::expand_browser_word("--url=%s%%s", url), (format!("--url={url}%s"), true));
        assert_eq!(super::expand_browser_word("trailing%", url), ("trailing%".to_owned(), false));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    /// Once the launcher exits it is waited for: its process entry goes
    /// (a zombie keeps one, in state Z, until the viewer exits).
    #[test]
    fn launcher_is_waited_for() {
        let id = super::spawn_waited(&mut std::process::Command::new("true"), |_| ()).expect("true runs");
        let stat = format!("/proc/{id}/stat");
        let start = std::time::Instant::now();
        while let Ok(text) = std::fs::read_to_string(&stat) {
            let state = text.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next());
            assert!(start.elapsed() < std::time::Duration::from_secs(5), "still there, state {state:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
