// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/llwatchdog.cpp, llcommon/llwatchdog.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! When the graphics card stops finishing frames: the renderer no longer
//! waits for it on the main thread (aurora-render, `Renderer::stalled_for`),
//! so the window keeps answering, the world and the sound go on. Nothing
//! can be drawn, though: after [`NOTICE_AFTER`] a native message box says
//! the card does not answer, with what to try, and asks whether to keep
//! waiting or to close the viewer (logged out properly). The render
//! thread's stack goes to the crash session, so a session closed now is
//! reported as "GPU not responding" and the next start offers the safe
//! graphics. When frames come again the box goes away by itself. A box the
//! system could not show (no zenity on Linux, or one that cannot open its
//! window, the alert or message box refused, no thread for it) is no answer:
//! the viewer keeps waiting, as if nobody had answered yet, and tries the
//! box again [`NOTICE_AGAIN`] later.
//! Closing the window still closes the viewer (`gpu_stall.close`, app.rs).
//! The notice counts only the time outside the render thread's setup
//! (`Renderer::stalled_outside_setup`): NVIDIA's DLSS start after a driver
//! update rebuilds its cache for seconds in one frame, on a card that
//! answers, and showed this notice on a tester's PC. The records count the
//! whole hold, naming the setup in it ([`setup_note`]), from 6 s of it: a
//! viewer closed or ended from outside during a setup that hangs offers the
//! safe graphics at the next start.
//! The Legacy Viewer has no such notice: its LLWatchdog
//! (indra/llcommon/llwatchdog.cpp) ends a viewer whose main loop stops,
//! which only happens here if the main thread itself is stuck.
//!
//! When the card is lost for good (`Renderer::device_lost`: a driver reset,
//! the card removed), nothing will ever be drawn again: a box says so at
//! once, with what to try, and its OK closes the viewer the same way. The
//! session is reported as "GPU device lost", and the next start offers the
//! safe graphics too. The Legacy Viewer has no notice either.

use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// No frame for this long and the notice shows.
const NOTICE_AFTER: Duration = Duration::from_secs(6);
/// Kept waiting from the notice, or a notice that could not be shown: shown
/// again after this long if still stuck.
const NOTICE_AGAIN: Duration = Duration::from_secs(60);

/// What came back from the notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Wait,
    Close,
    /// The system could not show the box: nobody answered (#6976).
    NotShown,
}

/// What a platform's box gave back, before it is read as an [`Answer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// Answered with its first button (Yes) or not.
    Answered(bool),
    /// Taken down from here (the GPU answered, the viewer ends).
    // a box of Windows is taken down by its Yes button (`platform::close`)
    #[cfg_attr(windows, allow(dead_code))]
    Gone,
    /// The system could not show it, or it went away with no answer.
    Failed,
}

/// Yes keeps waiting; No and a box taken down close (a withdrawn box's
/// answer is dropped anyway); a box that could not be shown waits.
fn answer_of(shown: Shown) -> Answer {
    match shown {
        Shown::Answered(true) => Answer::Wait,
        Shown::Answered(false) | Shown::Gone => Answer::Close,
        Shown::Failed => Answer::NotShown,
    }
}

/// The exit code zenity is asked for (`ZENITY_CANCEL`, `ZENITY_ESC`) when
/// the user says No or closes the box. By default both are 1, which is also
/// how GTK ends a zenity that cannot open its window; zenity's own codes are
/// 0, 1, 5 and 255.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
const ZENITY_NO: i32 = 42;

/// What zenity's exit code says (None: ended by a signal): 0 is the first
/// button, [`ZENITY_NO`] the other one or the box closed; any other end
/// (no display, its own error) is a box that was not shown.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn zenity_outcome(code: Option<i32>) -> Shown {
    match code {
        Some(0) => Shown::Answered(true),
        Some(ZENITY_NO) => Shown::Answered(false),
        _ => Shown::Failed,
    }
}

/// A message box shown on its own thread (it runs its own message loop).
struct Notice {
    answer: std::sync::mpsc::Receiver<Answer>,
    /// The box's thread, to close it when the GPU answers again (0 before
    /// it is up).
    thread: Arc<AtomicU32>,
    /// Set before the box is closed from here: its answer is not the user's.
    withdrawn: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct GpuStall {
    /// The stall has been noted (log, crash session).
    noted: bool,
    /// The notice of this stall has been due (log, crash session again).
    notice_noted: bool,
    notice: Option<Notice>,
    /// When the user last chose to keep waiting, or the box could not be
    /// shown.
    waited_at: Option<Instant>,
    /// A box of this stall could not be shown, and that was logged.
    not_shown_noted: bool,
    /// The device loss has been noted and its box shown.
    lost: bool,
    /// Closing was asked from the notice.
    pub(super) close: bool,
    /// A recovery on a new window and device is to be tried (gpu_recovery.rs),
    /// with the safe graphics level when true.
    pub(super) recover: Option<bool>,
}

/// Whether to show the notice now.
fn notice_due(stalled: Duration, shown: bool, waited_at: Option<Instant>, now: Instant) -> bool {
    !shown && stalled >= NOTICE_AFTER && waited_at.is_none_or(|at| now.duration_since(at) >= NOTICE_AGAIN)
}

/// What a frame of a hold does, from the whole hold `held` and its part
/// `stalled` outside setup.
#[derive(Debug, PartialEq, Eq)]
struct Due {
    /// Record the stall: after [`NOTICE_AFTER`] of `held`, once per stall.
    record: bool,
    /// Note the notice as due: after as long of `stalled`, once per stall.
    notice: bool,
    /// Show the box ([`notice_due`], on `stalled` too).
    show: bool,
}

fn due(held: Duration, stalled: Duration, stall: &GpuStall, now: Instant) -> Due {
    Due {
        record: !stall.noted && held >= NOTICE_AFTER,
        notice: !stall.notice_noted && stalled >= NOTICE_AFTER,
        show: notice_due(stalled, stall.notice.is_some(), stall.waited_at, now),
    }
}

/// What the notice's answer does; `withdrawn`: the box was taken down from
/// here, so the answer is not the user's.
fn take_answer(stall: &mut GpuStall, answer: Answer, withdrawn: bool, now: Instant) {
    match answer {
        _ if withdrawn => {}
        Answer::Wait => stall.waited_at = Some(now),
        // no answer is not a "No": the viewer waits as if the box were
        // still up, and shows it again NOTICE_AGAIN later
        Answer::NotShown => {
            if !std::mem::replace(&mut stall.not_shown_noted, true) {
                log::warn!("the graphics card notice could not be shown: the viewer keeps waiting");
            }
            stall.waited_at = Some(now);
        }
        Answer::Close => {
            log::warn!("closing at the user's request while the graphics card does not answer");
            stall.close = true;
        }
    }
}

/// Keeps the stall's box just opened with [`show`]; one whose thread could
/// not be started was not shown either.
fn take_box(stall: &mut GpuStall, opened: Option<Notice>, now: Instant) {
    stall.notice = opened;
    if stall.notice.is_none() {
        take_answer(stall, Answer::NotShown, false, now);
    }
}

impl App {
    /// The state at a loss that begins a run of losses, for the report: a
    /// recovery notes its new renderer after it, the safe graphics level
    /// included (#2968). With no state noted yet, an earlier run's goes, so
    /// the report never names it for this loss.
    pub(super) fn note_state_at_loss(&self, now: Instant) {
        if !super::gpu_recovery::begins_run(&self.gpu_losses, now) {
            return;
        }
        match self.crash_kept.state() {
            Some(state) => crate::crash::note_state_at_loss(state),
            None => crate::crash::forget_state_at_loss(),
        }
    }

    /// Each frame, after the renderer was asked for one.
    pub(super) fn gpu_stall_frame(&mut self, renderer: &aurora_render::Renderer) {
        let now = Instant::now();
        // a VR session is not recovered yet (the AV plan): it closes as before
        let recovers = super::gpu_recovery::enabled(self.settings.gpu_recovery) && !renderer.vr_engaged();
        // once per loss, whether it is recovered or closes the viewer
        if renderer.device_lost() && !self.gpu_stall.lost {
            crate::crash::open_files_at_loss();
            self.note_state_at_loss(now);
        }
        if renderer.device_lost() && recovers && !self.gpu_stall.lost {
            crate::crash::gpu_loss_snapshot();
            use super::gpu_recovery::LossStep;
            match super::gpu_recovery::loss_step(&mut self.gpu_losses, now) {
                step @ (LossStep::Recover | LossStep::RecoverSafe) => {
                    let safe = step == LossStep::RecoverSafe;
                    log::error!(
                        "the graphics card is lost: recovering on a new window and device{}",
                        if safe {
                            " with the safe graphics (a second loss within minutes)"
                        } else {
                            ""
                        }
                    );
                    self.gpu_stall.lost = true;
                    self.gpu_stall.recover = Some(safe);
                    return;
                }
                LossStep::Close => log::error!("the graphics card is lost a third time within minutes: no recovery"),
            }
        }
        let stall = &mut self.gpu_stall;
        if renderer.device_lost() {
            if !std::mem::replace(&mut stall.lost, true) {
                log::error!("the graphics card is lost: notice shown, the viewer closes after it");
                crate::crash::gpu_lost();
                if let Some(notice) = stall.notice.take() {
                    withdraw(&notice);
                }
                let (title, body) = lost_text();
                stall.notice = show(title, body, false);
            }
            // its one button closes; a box that could not be shown, at once
            if stall.notice.as_ref().is_none_or(|n| n.answer.try_recv().is_ok()) {
                stall.notice = None;
                stall.close = true;
            }
            return;
        }
        // the whole hold, setup included, is how long the window has gone
        // without a frame
        match renderer.stalled_for() {
            Some(held) => {
                // what the notice counts: the hold outside setup, none
                // before 2 s of it
                let stalled = renderer.stalled_outside_setup().unwrap_or(Duration::ZERO);
                // recorded after 6 s of the whole hold, setup included: a
                // viewer ended from outside during a setup that hangs (the
                // task manager, a power cut) still offers the safe graphics
                // at the next start; recorded again when the notice is
                // due, with the setup the hold has by then
                let Due {
                    record,
                    notice,
                    show: box_due,
                } = due(held, stalled, stall, now);
                if record || notice {
                    stall.noted = true;
                    stall.notice_noted |= notice;
                    log::warn!(
                        "the graphics card has not finished a frame for {} s ({} s outside setup): {}",
                        held.as_secs(),
                        stalled.as_secs(),
                        if notice { "notice shown" } else { "recorded, no notice in setup" }
                    );
                    crate::crash::gpu_stalled(held.as_secs(), setup_note(renderer).as_deref(), renderer.info.software.is_some());
                }
                if box_due {
                    let (title, body) = text(held.as_secs(), self.options_ui.gpu_software.as_ref());
                    take_box(stall, show(title, body, true), now);
                }
            }
            None => {
                stall.notice_noted = false;
                if std::mem::take(&mut stall.noted) {
                    log::warn!("the graphics card answered again");
                    crate::crash::gpu_answered();
                }
                stall.waited_at = None;
                stall.not_shown_noted = false;
                if let Some(notice) = stall.notice.take() {
                    withdraw(&notice);
                }
            }
        }
        if let Some(answer) = stall.notice.as_ref().and_then(|n| n.answer.try_recv().ok()) {
            let withdrawn = stall.notice.take().is_some_and(|n| n.withdrawn.load(Ordering::Acquire));
            take_answer(stall, answer, withdrawn, now);
        }
    }
}

impl App {
    /// Closing from the notice: logged out and saved as usual. The render
    /// thread may never give the GPU back, and whatever waits for it at
    /// exit would keep the process alive: it ends at the latest 10 s later.
    pub(super) fn close_while_gpu_stalled(&mut self, event_loop: &ActiveEventLoop) {
        crate::crash::closing_on_card_trouble();
        let _ = std::thread::Builder::new().name("aurora-exit-guard".into()).spawn(|| {
            std::thread::sleep(Duration::from_secs(10));
            log::warn!("the graphics card kept the viewer from closing: ended");
            withdraw_all(Duration::from_secs(1));
            crate::logging::drain(crate::logging::DRAIN_WAIT);
            // without the libraries' exit and detach, which can fault in
            // the graphics driver after a loss (crash::end_process), and
            // without a flush a stuck thread's lock could hold up
            crate::crash::end_unflushed(0);
        });
        self.shutdown(event_loop);
    }
}

/// The box's title and text. On a software renderer (#3740) no graphics
/// card hangs: the processor draws every image, and a busy scene takes it
/// seconds, so the box says that rather than asking for a new driver. One
/// asked for shows no login card: the box says how to undo the choice.
pub(super) fn text(seconds: u64, software: Option<&aurora_render::adapter_choice::Software>) -> (String, String) {
    let seconds = seconds.to_string();
    match software {
        Some(aurora_render::adapter_choice::Software::Chosen) => (
            aurora_i18n::tr!("app-gpu-stall-software-title").to_string(),
            aurora_i18n::tr!("app-gpu-stall-software-chosen", seconds = seconds).to_string(),
        ),
        Some(_) => (
            aurora_i18n::tr!("app-gpu-stall-software-title").to_string(),
            aurora_i18n::tr!("app-gpu-stall-software", seconds = seconds).to_string(),
        ),
        None => (
            aurora_i18n::tr!("app-gpu-stall-title").to_string(),
            aurora_i18n::tr!("app-gpu-stall", seconds = seconds).to_string(),
        ),
    }
}

/// The device loss box's title and text.
pub(super) fn lost_text() -> (String, String) {
    (
        aurora_i18n::tr!("app-gpu-lost-title").to_string(),
        aurora_i18n::tr!("app-gpu-lost").to_string(),
    )
}

/// Set on the way out: the boxes still shown go away (`withdraw_all`).
static CLOSING: AtomicBool = AtomicBool::new(false);
/// The boxes shown right now, counted by their threads.
static SHOWN: AtomicUsize = AtomicUsize::new(0);

/// Opens the box on its own thread: nothing here waits for the answer. A
/// box that does not `ask` has OK alone, answered as Close, shown or not
/// (the device loss box: nothing will be drawn again). None when the thread
/// could not be started.
fn show(title: String, body: String, ask: bool) -> Option<Notice> {
    let (tx, answer) = std::sync::mpsc::channel();
    let thread = Arc::new(AtomicU32::new(0));
    let withdrawn = Arc::new(AtomicBool::new(false));
    let notice = Notice {
        answer,
        thread: thread.clone(),
        withdrawn: withdrawn.clone(),
    };
    // counted before the thread runs: a viewer ending meanwhile waits for it
    SHOWN.fetch_add(1, Ordering::AcqRel);
    let spawned = std::thread::Builder::new().name("aurora-gpu-notice".into()).spawn(move || {
        thread.store(platform::thread_id(), Ordering::Release);
        let gone = || withdrawn.load(Ordering::Acquire) || CLOSING.load(Ordering::Acquire);
        let answer = if ask {
            answer_of(platform::ask(&title, &body, &gone))
        } else {
            platform::tell(&title, &body, &gone);
            Answer::Close
        };
        let _ = tx.send(answer);
        SHOWN.fetch_sub(1, Ordering::AcqRel);
    });
    match spawned {
        Ok(_) => Some(notice),
        Err(e) => {
            SHOWN.fetch_sub(1, Ordering::AcqRel);
            log::warn!("graphics card notice not shown: {e}");
            None
        }
    }
}

/// The render thread's setup inside the frame held now, for the stall's
/// records (`gpu-stall.txt`'s second line), or `None` without any.
pub(super) fn setup_note(renderer: &aurora_render::Renderer) -> Option<String> {
    renderer.stall_setup().map(|(setup, running)| match running {
        Some(what) => format!("{} s of it, {what} still running", setup.as_secs()),
        None => format!("{} s of it, all over", setup.as_secs()),
    })
}

/// The GPU answered again: the box closes as if "keep waiting" was chosen.
fn withdraw(notice: &Notice) {
    notice.withdrawn.store(true, Ordering::Release);
    platform::close(notice.thread.load(Ordering::Acquire));
}

/// The viewer ends: the boxes still shown go away with it, waiting at most
/// `within` for their threads to take them down. On macOS and Linux the box
/// belongs to another process (UserNotificationCenter, zenity), which keeps
/// it on the screen after the viewer is gone, its buttons answering no one;
/// a box of Windows goes with the process.
pub(crate) fn withdraw_all(within: Duration) {
    CLOSING.store(true, Ordering::Release);
    if cfg!(windows) {
        return;
    }
    let until = Instant::now() + within;
    while SHOWN.load(Ordering::Acquire) > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
mod platform {
    use super::Shown;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, IDYES, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MESSAGEBOX_RESULT,
        MESSAGEBOX_STYLE, MessageBoxW, PostMessageW, WM_COMMAND,
    };

    pub fn thread_id() -> u32 {
        // SAFETY: no argument, no state changed.
        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
    }

    fn message_box(title: &str, body: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (title, body) = (wide(title), wide(body));
        // SAFETY: both strings are zero-terminated and outlive the call; no
        // owner window (the viewer's belongs to the main thread).
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                body.as_ptr(),
                title.as_ptr(),
                style | MB_TOPMOST | MB_SETFOREGROUND,
            )
        }
    }

    /// Yes or No. A box with no Cancel button cannot be dismissed any other
    /// way than by an answer. Withdrawn by `close`, not `gone`. 0 is a box
    /// that could not be shown (MessageBoxW's failure).
    pub fn ask(title: &str, body: &str, _gone: &dyn Fn() -> bool) -> Shown {
        match message_box(title, body, MB_YESNO | MB_ICONWARNING) {
            0 => {
                log::warn!(
                    "graphics card notice not shown: MessageBoxW failed ({})",
                    std::io::Error::last_os_error()
                );
                Shown::Failed
            }
            answer => Shown::Answered(answer == IDYES),
        }
    }

    /// OK alone: returns when it is pressed.
    pub fn tell(title: &str, body: &str, _gone: &dyn Fn() -> bool) {
        message_box(title, body, MB_OK | MB_ICONERROR);
    }

    /// The box's own answer to its Yes button: unlike a click on the button
    /// (BM_CLICK), it works while the box is not the active window.
    unsafe extern "system" fn press_yes(window: HWND, _: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: a window of the box's thread, handed by EnumThreadWindows;
        // posting a message to it reads nothing of ours.
        unsafe { PostMessageW(window, WM_COMMAND, IDYES as usize, 0) };
        1
    }

    /// Answers the box of that thread with Yes.
    pub fn close(thread: u32) {
        if thread != 0 {
            // SAFETY: the callback only uses the handles it is given.
            unsafe { EnumThreadWindows(thread, Some(press_yes), 0) };
        }
    }
}

/// How often a box's thread on macOS and Linux looks whether it is to go
/// away (the GPU answered, the viewer ends).
#[cfg(not(windows))]
const POLL: Duration = Duration::from_millis(100);

/// A CFUserNotification, the alert rfd showed here before: the
/// UserNotificationCenter process draws it, so it neither stops the main
/// thread (an NSAlert would, and no frame could withdraw it: a demo frame of
/// the macOS merge queue hung an hour on one) nor goes away with the viewer.
/// Unlike rfd's `CFUserNotificationDisplayAlert`, the box is kept, so that
/// its thread can cancel it.
#[cfg(target_os = "macos")]
mod platform {
    use super::{POLL, Shown};
    use objc2_core_foundation::{
        CFDictionary, CFOptionFlags, CFString, CFUserNotification, kCFUserNotificationAlertHeaderKey, kCFUserNotificationAlertMessageKey,
        kCFUserNotificationAlternateButtonTitleKey, kCFUserNotificationCautionAlertLevel, kCFUserNotificationDefaultButtonTitleKey,
        kCFUserNotificationDefaultResponse, kCFUserNotificationStopAlertLevel,
    };

    /// `CFUserNotificationReceiveResponse` when no answer came within its
    /// timeout (`MACH_RCV_TIMED_OUT`, mach/message.h): the box is still up.
    const TIMED_OUT: i32 = 0x1000_4003;
    /// The button pressed, in the response flags.
    const BUTTON: CFOptionFlags = 0x3;

    pub fn thread_id() -> u32 {
        0
    }

    /// Yes or No.
    pub fn ask(title: &str, body: &str, gone: &dyn Fn() -> bool) -> Shown {
        match show(title, body, kCFUserNotificationCautionAlertLevel, Some(("Yes", "No")), gone) {
            Ok(Some(button)) => Shown::Answered(button == kCFUserNotificationDefaultResponse),
            Ok(None) => Shown::Gone,
            Err(()) => Shown::Failed,
        }
    }

    /// OK alone.
    pub fn tell(title: &str, body: &str, gone: &dyn Fn() -> bool) {
        let _ = show(title, body, kCFUserNotificationStopAlertLevel, None, gone);
    }

    /// The button pressed; None when the box was taken down from here;
    /// Err when it was not shown, or went away with no answer.
    fn show(
        title: &str,
        body: &str,
        level: CFOptionFlags,
        buttons: Option<(&str, &str)>,
        gone: &dyn Fn() -> bool,
    ) -> Result<Option<CFOptionFlags>, ()> {
        let (header, message) = (CFString::from_str(title), CFString::from_str(body));
        let (yes, no) = buttons.map(|(y, n)| (CFString::from_str(y), CFString::from_str(n))).unzip();
        // SAFETY: CoreFoundation's constant keys, only read.
        let fields = unsafe {
            [
                (kCFUserNotificationAlertHeaderKey, Some(&*header)),
                (kCFUserNotificationAlertMessageKey, Some(&*message)),
                (kCFUserNotificationDefaultButtonTitleKey, yes.as_deref()),
                (kCFUserNotificationAlternateButtonTitleKey, no.as_deref()),
            ]
        };
        let (keys, values): (Vec<&CFString>, Vec<&CFString>) = fields.into_iter().filter_map(|(key, value)| Some((key?, value?))).unzip();
        let fields = CFDictionary::from_slices(&keys, &values);
        let mut error = 0;
        // SAFETY: `error` is a valid out pointer; the dictionary maps the
        // documented keys to strings. No timeout: the box stays until it is
        // answered or cancelled.
        let Some(notice) = (unsafe { CFUserNotification::new(None, 0.0, level, &mut error, Some(fields.as_opaque())) }) else {
            log::warn!("graphics card notice not shown: CFUserNotificationCreate failed ({error})");
            return Err(());
        };
        loop {
            if gone() {
                notice.cancel();
                return Ok(None);
            }
            let mut response: CFOptionFlags = 0;
            // SAFETY: `response` is a valid out pointer.
            match unsafe { notice.receive_response(POLL.as_secs_f64(), &mut response) } {
                0 => return Ok(Some(response & BUTTON)),
                TIMED_OUT => {}
                e => {
                    log::warn!("graphics card notice: no answer ({e:#x})");
                    notice.cancel();
                    return Err(());
                }
            }
        }
    }

    /// The box's thread sees `withdrawn` and cancels it.
    pub fn close(_thread: u32) {}
}

/// zenity, the program rfd ran here before: a process of its own, which
/// keeps its box on the screen after the viewer is gone. Run here, it is
/// ended when the box is to go away.
#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
mod platform {
    use super::{POLL, Shown, ZENITY_NO, zenity_outcome};
    use std::process::{Command, Stdio};

    pub fn thread_id() -> u32 {
        0
    }

    /// Yes or No; closing the box (Esc, its close button) exits as No does.
    pub fn ask(title: &str, body: &str, gone: &dyn Fn() -> bool) -> Shown {
        zenity("--question", title, body, gone)
    }

    /// OK alone.
    pub fn tell(title: &str, body: &str, gone: &dyn Fn() -> bool) {
        zenity("--error", title, body, gone);
    }

    /// Runs zenity until it is answered ([`zenity_outcome`]) or `gone`; no
    /// zenity is a box that was not shown.
    fn zenity(kind: &str, title: &str, body: &str, gone: &dyn Fn() -> bool) -> Shown {
        let mut command = Command::new("zenity");
        command
            .args(["--no-markup", kind, "--title", title, "--text", body])
            .env("ZENITY_CANCEL", ZENITY_NO.to_string())
            .env("ZENITY_ESC", ZENITY_NO.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // (with the card at a standstill a program started directly would
        // wait for it, the box never shown)
        let mut child = match aurora_child::spawn(&mut command) {
            Ok(child) => child,
            Err(e) => {
                log::warn!("graphics card notice not shown (zenity): {e}");
                return Shown::Failed;
            }
        };
        loop {
            if gone() {
                let _ = child.kill();
                let _ = child.wait();
                return Shown::Gone;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    let shown = zenity_outcome(status.code());
                    if shown == Shown::Failed {
                        log::warn!("graphics card notice not shown (zenity ended with {status})");
                    }
                    return shown;
                }
                Ok(None) => std::thread::sleep(POLL),
                Err(e) => {
                    log::warn!("graphics card notice: no answer (zenity): {e}");
                    let _ = child.kill();
                    return Shown::Failed;
                }
            }
        }
    }

    /// The box's thread sees `withdrawn` and ends zenity.
    pub fn close(_thread: u32) {}
}

/// iPadOS: the system's alert, which the viewer cannot take back once it
/// is up.
#[cfg(target_os = "ios")]
mod platform {
    pub fn thread_id() -> u32 {
        0
    }

    /// Not asked: an alert left on the screen after the card answered again
    /// would close a viewer that works. The viewer keeps waiting, and the
    /// system ends an app that stops answering for good.
    pub fn ask(title: &str, _body: &str, _gone: &dyn Fn() -> bool) -> super::Shown {
        log::warn!("graphics card notice not shown on this system, the viewer keeps waiting: {title}");
        super::Shown::Failed
    }

    /// OK alone; this thread waits for it.
    pub fn tell(title: &str, body: &str, gone: &dyn Fn() -> bool) {
        if gone() {
            return;
        }
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(title)
            .set_description(body)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }

    pub fn close(_thread: u32) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_in_setup_is_recorded_at_6_s_and_its_notice_waits_for_6_s_outside() {
        let s = Duration::from_secs;
        let now = Instant::now();
        let step = |held, stalled, noted, notice_noted| {
            let stall = GpuStall {
                noted,
                notice_noted,
                ..GpuStall::default()
            };
            let Due { record, notice, show } = due(held, stalled, &stall, now);
            (record, notice, show)
        };
        // a stall with no setup: all at 6 s, as before
        assert_eq!(step(s(5), s(5), false, false), (false, false, false));
        assert_eq!(step(s(6), s(6), false, false), (true, true, true));
        // 7 s held, 6 of them in setup: recorded, no box
        assert_eq!(step(s(7), s(1), false, false), (true, false, false));
        // 30 s held, all in setup: no box (the whole hold would show it)
        assert_eq!(step(s(30), Duration::ZERO, true, false), (false, false, false));
        assert_eq!(step(s(20), s(5), true, false), (false, false, false));
        // 6 s outside setup: the box, its line once
        assert_eq!(step(s(66), s(6), true, false), (false, true, true));
        assert_eq!(step(s(70), s(10), true, true), (false, false, true));
    }

    #[test]
    fn the_notice_waits_for_a_real_stall_and_for_the_user_s_patience() {
        let now = Instant::now();
        assert!(!notice_due(Duration::from_secs(3), false, None, now));
        assert!(notice_due(NOTICE_AFTER, false, None, now));
        assert!(!notice_due(Duration::from_secs(30), true, None, now), "already shown");
        // kept waiting a moment ago: not again at once, but later
        assert!(!notice_due(Duration::from_secs(30), false, Some(now), now));
        assert!(notice_due(Duration::from_secs(90), false, Some(now), now + NOTICE_AGAIN));
    }

    #[test]
    fn a_box_that_could_not_be_shown_is_no_answer() {
        assert_eq!(answer_of(Shown::Answered(true)), Answer::Wait);
        assert_eq!(answer_of(Shown::Answered(false)), Answer::Close);
        assert_eq!(answer_of(Shown::Gone), Answer::Close);
        assert_eq!(answer_of(Shown::Failed), Answer::NotShown);
    }

    #[test]
    fn a_zenity_that_could_not_open_its_window_is_not_a_no() {
        assert_eq!(zenity_outcome(Some(0)), Shown::Answered(true));
        assert_eq!(zenity_outcome(Some(ZENITY_NO)), Shown::Answered(false));
        // 1: GTK found no display; 5 and 255: zenity's timeout and error;
        // None: ended by a signal
        for code in [Some(1), Some(5), Some(255), None] {
            assert_eq!(zenity_outcome(code), Shown::Failed, "{code:?}");
        }
    }

    #[test]
    fn a_notice_not_shown_keeps_waiting_and_is_due_again_after_60_s() {
        let now = Instant::now();
        let stalled = Duration::from_secs(30);
        let mut stall = GpuStall::default();
        take_answer(&mut stall, Answer::NotShown, false, now);
        assert!(!stall.close, "nobody asked to close");
        assert!(stall.not_shown_noted);
        assert!(!notice_due(stalled, false, stall.waited_at, now), "not every frame");
        assert!(!notice_due(
            stalled,
            false,
            stall.waited_at,
            now + NOTICE_AGAIN - Duration::from_secs(1)
        ));
        assert!(notice_due(stalled, false, stall.waited_at, now + NOTICE_AGAIN));
        // not shown again a minute later: still waiting, from then on
        let later = now + NOTICE_AGAIN;
        take_answer(&mut stall, Answer::NotShown, false, later);
        assert!(!stall.close);
        assert_eq!(stall.waited_at, Some(later));
    }

    #[test]
    fn a_box_with_no_thread_is_due_again_after_60_s_not_every_frame() {
        let now = Instant::now();
        let stalled = Duration::from_secs(30);
        let mut stall = GpuStall::default();
        take_box(&mut stall, None, now);
        assert!(!stall.close && stall.notice.is_none() && stall.not_shown_noted);
        let frame = now + Duration::from_millis(16);
        assert!(!due(stalled, stalled, &stall, frame).show, "not every frame");
        assert!(due(stalled, stalled, &stall, now + NOTICE_AGAIN).show);
        // a box that opened is up: not due while it is, nothing waited for
        let (_tx, answer) = std::sync::mpsc::channel();
        let mut stall = GpuStall::default();
        take_box(
            &mut stall,
            Some(Notice {
                answer,
                thread: Arc::default(),
                withdrawn: Arc::default(),
            }),
            now,
        );
        assert!(stall.waited_at.is_none() && !stall.not_shown_noted);
        assert!(!due(stalled, stalled, &stall, now + NOTICE_AGAIN).show);
    }

    #[test]
    fn close_closes_and_wait_waits_60_s() {
        let now = Instant::now();
        let stalled = Duration::from_secs(30);
        let mut closing = GpuStall::default();
        take_answer(&mut closing, Answer::Close, false, now);
        assert!(closing.close);
        let mut waiting = GpuStall::default();
        take_answer(&mut waiting, Answer::Wait, false, now);
        assert!(!waiting.close && !waiting.not_shown_noted);
        assert!(!notice_due(
            stalled,
            false,
            waiting.waited_at,
            now + NOTICE_AGAIN - Duration::from_secs(1)
        ));
        assert!(notice_due(stalled, false, waiting.waited_at, now + NOTICE_AGAIN));
        // a box taken down from here: its answer is not the user's
        let mut withdrawn = GpuStall::default();
        take_answer(&mut withdrawn, Answer::Close, true, now);
        assert!(!withdrawn.close && withdrawn.waited_at.is_none());
    }

    #[test]
    fn the_text_says_how_long_and_what_to_try() {
        use aurora_render::adapter_choice::Software;
        let (title, body) = text(12, None);
        assert!(!title.is_empty());
        assert!(body.contains("12"));
        assert!(body.lines().count() >= 5, "{body}");
        // a software renderer: its own words, not the driver advice
        let (soft_title, soft) = text(12, Some(&Software::NoGpu { asked: None }));
        assert_ne!(soft_title, title);
        assert!(soft.contains("12") && soft != body);
        assert!(soft.lines().count() >= 5, "{soft}");
        // one asked for: no login card to point at, how to undo the choice
        let (chosen_title, chosen) = text(12, Some(&Software::Chosen));
        assert_eq!(chosen_title, soft_title);
        assert!(chosen.contains("12") && chosen != soft && chosen.contains("AURORA_GPU"));
        assert!(chosen.lines().count() >= 5, "{chosen}");
    }

    #[test]
    fn the_loss_text_says_what_to_try() {
        let (title, body) = lost_text();
        assert!(!title.is_empty());
        assert!(body.lines().count() >= 5, "{body}");
    }
}
