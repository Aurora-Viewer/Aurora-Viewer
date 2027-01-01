// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/desktopnotifierlinux.cpp
//     Copyright (c) 2010 Discrete Dreamscape All rights reserved
//     3-clause BSD
//   [Firestorm] newview/fskeywords.cpp, newview/fskeywords.h
//     Copyright (C) 2011, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (FS:KC, keyword alerts) and PanteraPolnocy
//     (FS:PP, keyword alert sound)
//   [Firestorm] newview/growlmanager.cpp
//     Copyright (c) 2010 Katharine Berry All rights reserved
//     3-clause BSD
//     with changes by Liny Odell (FS:LO, Firestorm port of Growl)
//   [Firestorm] newview/growlnotifierwin.cpp
//     Copyright (c) 2009, Greg Hendrickson (LordGregGreg Back)
//     3-clause BSD
//   [Firestorm] newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Tozh Taurog (FS:TT, account name in the window title)
//   [Firestorm] newview/llchiclet.cpp, newview/llchicletbar.cpp,
//   newview/llchicletbar.h, newview/llimprocessing.cpp,
//   newview/llscriptfloater.cpp, newview/llscriptfloater.h,
//   llwindow/llwindow.cpp, llwindow/llwindow.h,
//   llwindow/llwindowmacosx.cpp, llwindow/llwindowmacosx.h,
//   llwindow/llwindowsdl.cpp, llwindow/llwindowsdl.h,
//   llwindow/llwindowwin32.cpp, llwindow/llwindowwin32.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, flash on messages and dialogs),
//     Kadah Coba (FS:KC, flash on object IMs), PanteraPolnocy (FS:PP, flash
//     on teleport requests) and Ansariel Hiller (FS:Ansariel, unread count
//     in the window title)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What `world/attention.rs` records, decided and done: the taskbar flash
//! (LLWindowWin32::flashIcon, indra/llwindow/llwindowwin32.cpp) and the
//! system notification (GrowlManager::performNotification / shouldNotify,
//! indra/newview/growlmanager.cpp, originally BSD-3-Clause, Copyright (c)
//! 2010 Katharine Berry: its notice is at the top of `world/attention.rs`
//! and in NOTICE.md), and the click on a
//! notification, which brings the window back to what it told.

use super::App;
use crate::keywords::KeywordSettings;
use crate::settings::Settings;
use crate::system_notify::Kind;
use crate::world::attention::{Cause, Notice, Open};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use winit::window::WindowId;

/// GROWL_THROTTLE_TIME: a second notification with the same title within
/// this time is dropped.
const THROTTLE: Duration = Duration::from_secs(1);
/// GROWL_THROTTLE_CLEANUP_PERIOD.
const THROTTLE_CLEANUP: Duration = Duration::from_secs(300);
/// GROWL_MAX_BODY_LENGTH (characters here, bytes there).
const MAX_BODY: usize = 255;
/// The notifications whose click is still remembered.
const KEEP_OPENS: usize = 64;

#[derive(Default)]
pub struct State {
    /// Started with the first notification (the setting off: never).
    notifier: Option<crate::system_notify::Notifier>,
    throttle: Throttle,
    next_id: u64,
    /// What a click on each notification shown opens.
    opens: VecDeque<(u64, Open)>,
    /// A flash asked during the frame, done once the window is back.
    flash: bool,
    /// The window is not the foreground window, or is minimized, as
    /// Windows says between frames (LLWindowWin32::flashIcon asks
    /// GetForegroundWindow): the focus events can miss a minimize.
    behind: bool,
    /// The messages are those a test simulates, in a window left behind the
    /// others (window_show.rs) and not on the taskbar: no news for the user.
    quiet: bool,
    pub(super) title: MainTitle,
}

impl State {
    /// A logout: a notification still in the system's list opens nothing in
    /// the next account.
    pub(super) fn session_ended(&mut self) {
        self.opens.clear();
    }
}

/// The titles told lately (GrowlManager::mTitleTimers).
#[derive(Default)]
struct Throttle {
    seen: HashMap<String, Instant>,
    cleaned: Option<Instant>,
}

impl Throttle {
    /// The title may be told now. A repeat within the second is dropped and
    /// starts the second again, as performNotification does.
    fn allow(&mut self, title: &str, now: Instant) -> bool {
        if self.cleaned.is_none_or(|t| now.duration_since(t) >= THROTTLE_CLEANUP) {
            self.seen.clear();
            self.cleaned = Some(now);
        }
        let repeat = self.seen.get(title).is_some_and(|t| now.duration_since(*t) < THROTTLE);
        self.seen.insert(title.to_owned(), now);
        !repeat
    }
}

/// Whether a cause flashes the taskbar, by the settings
/// (processNewMessage: FSFlashOnMessage, FSFlashOnObjectIM for the objects'
/// messages; LLScriptFloaterManager: FSFlashOnScriptDialog).
pub fn flashes(cause: Cause, s: &Settings) -> bool {
    match cause {
        Cause::Message | Cause::Offer | Cause::Mention => s.flash_on_message,
        Cause::ObjectIm => s.flash_on_message && s.flash_on_object_im,
        Cause::ScriptDialog => s.flash_on_script_dialog,
        // FSKeywords::notify plays its sound and tells Growl, no flash
        Cause::Keyword | Cause::Presence(_) | Cause::Notice => false,
    }
}

/// The keyword sound to play (PlayModeUISndFSKeywordSound,
/// UISndFSKeywordSound), under the "Interface sounds" switch.
pub fn keyword_sound(s: &Settings, k: &KeywordSettings) -> Option<uuid::Uuid> {
    (s.audio.ui_sounds && k.play_sound && !k.sound.is_nil()).then_some(k.sound)
}

/// Whether the system is told now (GrowlManager::shouldNotify): turned on,
/// never in do not disturb, and only while the window is not in front
/// unless FSGrowlWhenActive. `forced`: turned on by AURORA_DEMO_ATTENTION,
/// which is there to show them; `quiet`: a test's messages otherwise
/// ([`State::quiet`]).
pub fn notifies(s: &Settings, forced: bool, in_front: bool, dnd: bool, quiet: bool) -> bool {
    (forced || s.system_notifications && !quiet) && !dnd && (s.system_notifications_when_active || !in_front)
}

/// LLChicletBar's counter: at most 99, then "99+" (max_displayed_count).
const MAX_TITLE_COUNT: usize = 99;
/// LLStringUtil::truncate(window_title, 255), in characters here.
const MAX_TITLE: usize = 255;

/// The window title with the unread IMs before it, "(3) Aurora Viewer…"
/// (FSShowMessageCountInWindowTitle,
/// LLIMWellChiclet::updateApplicationWindowTitle, llchiclet.cpp).
pub fn titled(title: &str, unread: usize, on: bool) -> String {
    if !on || unread == 0 {
        return title.to_owned();
    }
    format!("{}{title}", unread_prefix(unread)).chars().take(MAX_TITLE).collect()
}

fn unread_prefix(unread: usize) -> String {
    match unread {
        0 => String::new(),
        1..=MAX_TITLE_COUNT => format!("({unread}) "),
        _ => format!("({MAX_TITLE_COUNT}+) "),
    }
}

/// The account's name after the window title, from the login response. Port
/// of LLAppViewer::handleLoginComplete (Firestorm,
/// indra/newview/llappviewer.cpp, originally LGPL 2.1), which leaves the
/// "Resident" last name out. Alchemy adds the avatar's full name there; the
/// Second Life viewer names no account. Aurora shortens the name when needed,
/// so that the title and the build profile keep their space, and takes it
/// away on the login screen, where those viewers close.
pub(super) fn account_label(first: &str, last: &str) -> Option<String> {
    fn single_line(input: &str) -> String {
        input
            .chars()
            .filter_map(|c| match c {
                '\r' | '\n' | '\t' | '\x0b' | '\x0c' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .collect()
    }
    let first = single_line(first);
    let first = first.trim();
    if first.is_empty() {
        return None;
    }
    let last = single_line(last);
    Some(crate::world::social::format_name(first, last.trim()))
}

/// Holds the account's place while the catalogue writes the title around
/// it. The name goes in last: the localization layer writes the grid's
/// currency for every "L$" of what it formats, a name's too. Neither a name
/// (`account_label`) nor a command line can hold this character.
const ACCOUNT_SLOT: &str = "\0";

/// The title with the account in its place. Only the account gives way in a
/// title too long: what stands around it is measured first, the statuses
/// included, wherever and however often the catalogue puts the title. None
/// when not even its first letter has room.
fn place_account(around: &str, account: &str) -> Option<String> {
    let slots = around.matches(ACCOUNT_SLOT).count();
    let room = MAX_TITLE.saturating_sub(around.chars().count() - slots) / slots.max(1);
    if account.chars().count() <= room {
        return Some(around.replace(ACCOUNT_SLOT, account));
    }
    (room >= 2).then(|| {
        let shortened: String = account.chars().take(room - 1).chain(std::iter::once('…')).collect();
        around.replace(ACCOUNT_SLOT, &shortened)
    })
}

/// What the main window's title says beside the account.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct TitleInputs {
    /// The catalogue in use and the money symbol (`aurora_i18n::changes`).
    changes: u64,
    unread: usize,
    /// Gaming mode (gaming_mode.rs), said in the pause's place.
    gaming: bool,
    /// The 3D paused behind on a busy card (busy_pause.rs).
    paused: bool,
    /// The render targets waiting for video memory.
    video_memory_full: bool,
}

impl TitleInputs {
    fn annotate(self, mut title: String) -> String {
        if self.gaming {
            title = aurora_i18n::tr!("gaming-mode-window-title", title = title.as_str());
        } else if self.paused {
            title = aurora_i18n::tr!("busy-pause-window-title", title = title.as_str());
        }
        if self.video_memory_full {
            title = aurora_i18n::tr!("video-memory-full-window-title", title = title.as_str());
        }
        title
    }

    fn compose(self, base: &crate::cli::TitleParts<'_>, account: Option<&str>) -> String {
        if let Some(account) = account {
            let named = format!("{}{}", unread_prefix(self.unread), base.render(Some(ACCOUNT_SLOT)));
            if let Some(title) = place_account(&self.annotate(named), account) {
                return title;
            }
        }
        self.annotate(titled(&base.render(None), self.unread, true))
    }
}

#[derive(Default)]
pub(super) struct MainTitle {
    account: Option<String>,
    composed: Option<(TitleInputs, String)>,
    applied: Option<(WindowId, String)>,
}

impl MainTitle {
    pub(super) fn set_account(&mut self, account: Option<String>) {
        if self.account != account {
            self.account = account;
            self.composed = None;
        }
    }

    pub(super) fn text(&mut self, inputs: TitleInputs) -> &str {
        if self.composed.as_ref().is_some_and(|(previous, _)| *previous != inputs) {
            self.composed = None;
        }
        &self
            .composed
            .get_or_insert_with(|| (inputs, inputs.compose(&crate::cli::window_title_parts(), self.account.as_deref())))
            .1
    }

    pub(super) fn applied(&mut self, window: WindowId, title: String) {
        self.applied = Some((window, title));
    }

    fn update(&mut self, window: WindowId, inputs: TitleInputs, set_title: impl FnOnce(&str)) {
        self.text(inputs);
        if let Some((_, want)) = &self.composed
            && !self.applied.as_ref().is_some_and(|(id, shown)| *id == window && shown == want)
        {
            set_title(want);
            self.applied(window, want.clone());
        }
    }
}

/// What a notification opens, without its session (for the log).
fn kind_of(open: Open) -> &'static str {
    match open {
        Open::Conversation(_) => "conversation",
        Open::NearbyChat => "nearby chat",
        Open::Notifications => "notifications",
        Open::Window => "window",
    }
}

/// What the system is told a notification is, from why it came and what
/// it opens: a message in a conversation is an IM, one in nearby chat the
/// grid's system, one under the bell a notice (an alert, a group notice, an
/// answer to an offer).
pub fn toast_kind(cause: Cause, open: Open) -> Kind {
    match cause {
        Cause::Message => match open {
            Open::Conversation(_) => Kind::Message,
            Open::NearbyChat => Kind::System,
            Open::Notifications | Open::Window => Kind::Notice,
        },
        Cause::Offer => Kind::Offer,
        Cause::ObjectIm => Kind::ObjectIm,
        Cause::ScriptDialog => Kind::ScriptDialog,
        Cause::Mention => Kind::Mention,
        Cause::Keyword => Kind::Keyword,
        Cause::Presence(true) => Kind::Online,
        Cause::Presence(false) => Kind::Offline,
        Cause::Notice => Kind::Notice,
    }
}

/// The conversation a notification belongs to, for the desktop to group
/// by: the session's id, one thread for every friend's online and offline
/// notice, else what the click opens.
pub fn thread_key(kind: Kind, open: Open) -> String {
    if matches!(kind, Kind::Online | Kind::Offline) {
        return crate::system_notify::PRESENCE_THREAD.to_owned();
    }
    match open {
        Open::Conversation(session) => session.to_string(),
        Open::NearbyChat => "nearby-chat".to_owned(),
        Open::Notifications => "notifications".to_owned(),
        Open::Window => "window".to_owned(),
    }
}

/// The body as the system shows it: one line of plain text, cut at
/// GROWL_MAX_BODY_LENGTH.
fn body_text(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(MAX_BODY) {
        Some((i, _)) => format!("{}…", &flat[..i]),
        None => flat,
    }
}

impl App {
    /// Each frame in world: what the world asked for since the last frame.
    pub(super) fn update_attention(&mut self) {
        let mut keyword_sound = None;
        for a in std::mem::take(&mut self.world.attention) {
            if self.attention.behind && flashes(a.cause, &self.settings) {
                self.flash_taskbar();
            }
            if a.cause == Cause::Keyword {
                // once a frame, however many lines arrived together
                keyword_sound = self::keyword_sound(&self.settings, &self.keyword_settings());
            }
            if let Some(notice) = a.notice {
                self.tell_system(a.cause, notice);
            }
        }
        if let Some(id) = keyword_sound {
            log::debug!(target: "ui_sound", "UISndFSKeywordSound ({id})");
            self.scene.sounds.want_kept(id);
            self.scene.sounds.play_ui(self.audio_engine.as_ref(), id);
        }
    }

    /// The keyword alerts in force: AURORA_DEMO_KEYWORDS's for the run
    /// (never saved), else the preferences'.
    pub(super) fn keyword_settings(&self) -> KeywordSettings {
        match crate::demo::keywords::settings() {
            Some(k) if self.demo => k,
            _ => self.settings.keywords.clone(),
        }
    }

    /// One system notification, when the settings, the focus, do not
    /// disturb and the throttle let it through.
    pub(super) fn tell_system(&mut self, cause: Cause, notice: Notice) {
        let forced = self.demo && crate::demo::attention::mode().is_some();
        if !notifies(
            &self.settings,
            forced,
            !self.attention.behind,
            self.world.status.dnd,
            self.attention.quiet,
        ) {
            return;
        }
        let world = &self.world;
        let name = |id: &uuid::Uuid, _mention: bool| world.social.avatar_names.complete(id);
        // a label still waiting for its name keeps the address: the
        // notification is not drawn again once it comes (#947)
        let app = |url: &str, link: &crate::slapp::AppLink| match crate::ui::chat::app_label(
            world,
            crate::world::names::NameScope::World,
            url,
            link,
        ) {
            label if label == "…" => crate::slapp::unescape(url),
            label => label,
        };
        let anonym = |id: uuid::Uuid| world.rlva_anonym_label(id);
        let title = body_text(&crate::ui::chat::plain_text(&notice.title, name, anonym, app));
        if title.is_empty() {
            return;
        }
        if !self.attention.throttle.allow(&title, Instant::now()) {
            log::info!("system notification dropped by the throttle");
            return;
        }
        let body = body_text(&crate::ui::chat::plain_text(&notice.body, name, anonym, app));
        let kind = toast_kind(cause, notice.open);
        let thread = thread_key(kind, notice.open);
        log::info!(
            "system notification shown ({}, {})",
            kind_of(notice.open),
            crate::system_notify::category(kind)
        );
        let st = &mut self.attention;
        st.next_id += 1;
        let id = st.next_id;
        st.opens.push_back((id, notice.open));
        if st.opens.len() > KEEP_OPENS {
            st.opens.pop_front();
        }
        st.notifier
            .get_or_insert_with(crate::system_notify::Notifier::start)
            .show(crate::system_notify::Toast {
                id,
                kind,
                thread,
                title,
                body,
            });
    }

    /// Between frames, the window at hand (the frame holds it): whether it
    /// is in front, the flash asked for, and the clicks on the notifications.
    pub(super) fn attention_window(&mut self) {
        if let Some(g) = &self.gfx {
            let minimized = g.window.is_minimized().unwrap_or(false);
            self.attention.quiet = kept_quiet(crate::window_show::left_behind(), minimized);
            self.attention.behind = !window_in_front(&g.window) && !self.attention.quiet;
        }
        self.update_main_title();
        if std::mem::take(&mut self.attention.flash)
            && let Some(g) = &self.gfx
        {
            #[cfg(windows)]
            {
                log::info!("taskbar flash");
                flash_window(&g.window);
            }
            #[cfg(not(windows))]
            if flashes_here(g.window.is_minimized()) {
                log::info!("taskbar flash");
                g.window
                    .request_user_attention(Some(winit::window::UserAttentionType::Informational));
            } else {
                log::debug!("taskbar flash skipped: the window is not minimized");
            }
        }
        self.attention_clicks();
    }

    /// What the main window's title says now. The unread count is that of
    /// the Conversations button (IMs, group chats, conferences), in world
    /// only.
    pub(super) fn main_title_inputs(&self) -> TitleInputs {
        let on = self.settings.unread_ims_in_window_title || (self.demo && crate::demo::im_announce::forced());
        let unread = if on && matches!(self.screen, super::Screen::World) {
            self.world.conversations_badge().min(MAX_TITLE_COUNT + 1)
        } else {
            0
        };
        TitleInputs {
            changes: aurora_i18n::changes(),
            unread,
            gaming: self.gaming_mode_rests(),
            paused: self.busy_pause.paused(),
            video_memory_full: self.last_render.video_memory_full,
        }
    }

    /// The title given to the window, only when it changes.
    fn update_main_title(&mut self) {
        if let Some(g) = &self.gfx {
            let inputs = self.main_title_inputs();
            self.attention.title.update(g.window.id(), inputs, |title| {
                g.window.set_title(title);
                // still on screen until the new one has drawn (gpu_recovery.rs)
                if let Some(old) = &self.retired_window {
                    old.set_title(title);
                }
            });
        }
    }

    /// A notification clicked: the window comes back (restored, in front)
    /// on its conversation, the nearby chat or the bell's list.
    fn attention_clicks(&mut self) {
        let Some(notifier) = &self.attention.notifier else {
            return;
        };
        let mut clicked = Vec::new();
        while let Some(id) = notifier.clicked() {
            clicked.push(id);
        }
        for id in clicked {
            let open = self.attention.opens.iter().find(|(i, _)| *i == id).map(|(_, o)| *o);
            if let Some(g) = &self.gfx {
                g.window.set_minimized(false);
                g.window.focus_window();
            }
            if !matches!(self.screen, super::Screen::World) {
                continue;
            }
            match open {
                Some(Open::Conversation(session)) => {
                    if !self.world.rlva_can_start_im(session) {
                        continue;
                    }
                    self.world.social.session_mut(session);
                    self.world.focus_conversation(session, true);
                    crate::ui::notifications::open_conversations(&self.egui_ctx, &mut self.panels.chat);
                }
                Some(Open::NearbyChat) => {
                    // its own window is shown at once, with nothing left for
                    // the next draw: what the user does after it stays
                    if !self.chat_ui.show_nearby_window(&self.egui_ctx) {
                        self.world.social.focus_im = Some(uuid::Uuid::nil());
                        self.world.social.focus_im_to_type = false;
                        crate::ui::notifications::open_conversations(&self.egui_ctx, &mut self.panels.chat);
                    }
                }
                Some(Open::Notifications) => self.notif_ui.open = true,
                Some(Open::Window) | None => {}
            }
        }
    }

    /// LLWindow::flashIcon(5.f): the taskbar button flashes ten times in
    /// five seconds, then stays lit until the window is activated
    /// (LLWindowWin32::flashIcon: FLASHW_TRAY, ICON_FLASH_TIME 0.5 s).
    pub(super) fn flash_taskbar(&mut self) {
        self.attention.flash = true;
    }

    /// The window is not in front (another window has the foreground, or
    /// it is minimized).
    pub(super) fn window_behind(&self) -> bool {
        self.attention.behind
    }
}

/// [`State::quiet`]; on the taskbar a test's window tells what arrives as any
/// other (AURORA_DEMO_ATTENTION).
fn kept_quiet(left_behind: bool, minimized: bool) -> bool {
    left_behind && !minimized
}

/// The window is the foreground window and not minimized.
#[cfg(windows)]
fn window_in_front(window: &winit::window::Window) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return true;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return true;
    };
    let hwnd = handle.hwnd.get() as HWND;
    // SAFETY: two read-only window manager queries on the window this
    // thread created.
    unsafe { GetForegroundWindow() == hwnd && IsIconic(hwnd) == 0 }
}

#[cfg(not(windows))]
fn window_in_front(window: &winit::window::Window) -> bool {
    window.has_focus() && !window.is_minimized().unwrap_or(false)
}

/// Whether the flash asked for (the window behind) is done, by what the
/// window says of being minimized. macOS bounces the icon whenever
/// (LLWindowMacOSX::flashIcon). Linux flashes only a minimized window
/// (LLWindowSDL::flashIcon, indra/llwindow/llwindowsdl.cpp): on Wayland a
/// window cannot know it (`None`), so it never flashes there. Wayland's
/// attention request is an xdg_activation one, and a compositor that grants
/// it switches to the viewer's workspace and focuses it.
#[cfg(not(windows))]
fn flashes_here(minimized: Option<bool>) -> bool {
    cfg!(target_os = "macos") || minimized == Some(true)
}

#[cfg(windows)]
fn flash_window(window: &winit::window::Window) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FLASHW_TRAY, FLASHWINFO, FlashWindowEx};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let info = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd: handle.hwnd.get() as HWND,
        dwFlags: FLASHW_TRAY,
        uCount: 10,
        dwTimeout: 500,
    };
    // SAFETY: a window manager call on the window this thread created,
    // with a filled FLASHWINFO of the right size.
    unsafe {
        FlashWindowEx(&info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_window_opened_behind_does_not_call_the_user() {
        // a launch for the user
        assert!(!kept_quiet(false, false) && !kept_quiet(false, true));
        // a test left behind on purpose: its simulated messages are not news
        assert!(kept_quiet(true, false));
        // unless it goes to the taskbar, as AURORA_DEMO_ATTENTION does
        assert!(!kept_quiet(true, true));
    }

    #[test]
    fn a_title_repeated_within_a_second_is_dropped() {
        let mut t = Throttle::default();
        let now = Instant::now();
        assert!(t.allow("Jane", now));
        assert!(!t.allow("Jane", now + Duration::from_millis(900)));
        // the drop started the second again
        assert!(!t.allow("Jane", now + Duration::from_millis(1800)));
        assert!(t.allow("Jane", now + Duration::from_millis(2900)));
        assert!(t.allow("Tom", now + Duration::from_millis(2900)));
    }

    #[test]
    fn the_flash_follows_its_settings() {
        let mut s = Settings::default();
        assert!(flashes(Cause::Message, &s) && flashes(Cause::Mention, &s) && flashes(Cause::ObjectIm, &s));
        assert!(flashes(Cause::Offer, &s));
        assert!(!flashes(Cause::ScriptDialog, &s) && !flashes(Cause::Notice, &s) && !flashes(Cause::Keyword, &s));
        assert!(!flashes(Cause::Presence(true), &s) && !flashes(Cause::Presence(false), &s));
        s.flash_on_message = false;
        assert!(!flashes(Cause::ObjectIm, &s) && !flashes(Cause::Mention, &s) && !flashes(Cause::Offer, &s));
        s.flash_on_script_dialog = true;
        assert!(flashes(Cause::ScriptDialog, &s));
    }

    #[test]
    fn each_notification_says_its_kind() {
        let session = Open::Conversation(uuid::Uuid::from_u128(7));
        assert_eq!(toast_kind(Cause::Message, session), Kind::Message);
        assert_eq!(toast_kind(Cause::Message, Open::NearbyChat), Kind::System);
        assert_eq!(toast_kind(Cause::Message, Open::Notifications), Kind::Notice);
        assert_eq!(toast_kind(Cause::Offer, Open::Notifications), Kind::Offer);
        assert_eq!(toast_kind(Cause::Mention, session), Kind::Mention);
        assert_eq!(toast_kind(Cause::Mention, Open::NearbyChat), Kind::Mention);
        assert_eq!(toast_kind(Cause::ObjectIm, Open::NearbyChat), Kind::ObjectIm);
        assert_eq!(toast_kind(Cause::Keyword, Open::NearbyChat), Kind::Keyword);
        assert_eq!(toast_kind(Cause::ScriptDialog, Open::Notifications), Kind::ScriptDialog);
        assert_eq!(toast_kind(Cause::Presence(true), session), Kind::Online);
        assert_eq!(toast_kind(Cause::Presence(false), session), Kind::Offline);
        assert_eq!(toast_kind(Cause::Notice, Open::Notifications), Kind::Notice);
        assert_eq!(toast_kind(Cause::Notice, Open::Window), Kind::Notice);
    }

    #[test]
    fn a_conversation_is_its_own_thread_and_presence_one_for_all() {
        let jane = uuid::Uuid::from_u128(7);
        let tom = uuid::Uuid::from_u128(8);
        let im = |id| thread_key(Kind::Message, Open::Conversation(id));
        assert_eq!(im(jane), jane.to_string());
        assert_ne!(im(jane), im(tom));
        // a mention or a keyword in a group chat joins its conversation
        assert_eq!(thread_key(Kind::Mention, Open::Conversation(jane)), im(jane));
        assert_eq!(thread_key(Kind::Keyword, Open::Conversation(jane)), im(jane));
        // every friend's online and offline notice share one thread
        assert_eq!(thread_key(Kind::Online, Open::Conversation(jane)), "presence");
        assert_eq!(thread_key(Kind::Offline, Open::Conversation(tom)), "presence");
        assert_eq!(thread_key(Kind::Mention, Open::NearbyChat), "nearby-chat");
        assert_eq!(thread_key(Kind::Offer, Open::Notifications), "notifications");
        assert_eq!(thread_key(Kind::Notice, Open::Window), "window");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_flashes_only_a_minimized_window() {
        assert!(flashes_here(Some(true)));
        assert!(!flashes_here(Some(false)), "behind but not minimized");
        assert!(!flashes_here(None), "Wayland: never, its request would focus the window");
    }

    #[test]
    fn the_keyword_sound_needs_its_switch_and_the_interface_sounds() {
        let mut s = Settings::default();
        let mut k = KeywordSettings::default();
        assert_eq!(keyword_sound(&s, &k), None, "off by default, like PlayModeUISndFSKeywordSound");
        k.play_sound = true;
        assert_eq!(keyword_sound(&s, &k), Some(crate::keywords::DEFAULT_SOUND));
        s.audio.ui_sounds = false;
        assert_eq!(keyword_sound(&s, &k), None);
        s.audio.ui_sounds = true;
        k.sound = uuid::Uuid::nil();
        assert_eq!(keyword_sound(&s, &k), None);
    }

    #[test]
    fn the_system_hears_only_in_the_background_and_never_in_do_not_disturb() {
        let mut s = Settings::default();
        assert!(!notifies(&s, false, false, false, false), "off by default, like FSEnableGrowl");
        assert!(notifies(&s, true, false, false, false), "the demo turns them on");
        s.system_notifications = true;
        assert!(notifies(&s, false, false, false, false));
        assert!(!notifies(&s, false, true, false, false));
        assert!(!notifies(&s, false, false, true, false));
        s.system_notifications_when_active = true;
        assert!(notifies(&s, false, true, false, false));
        assert!(!notifies(&s, false, true, true, false));
    }

    #[test]
    fn a_test_left_behind_keeps_its_messages_from_the_system() {
        let s = Settings {
            system_notifications: true,
            system_notifications_when_active: true,
            ..Settings::default()
        };
        assert!(
            !notifies(&s, false, true, false, true),
            "even with \"Even when Aurora is in front\""
        );
        assert!(
            notifies(&s, true, true, false, true),
            "but AURORA_DEMO_ATTENTION is there to show them"
        );
    }

    #[test]
    fn the_body_is_one_line_cut_at_255_characters() {
        assert_eq!(body_text("a\n b\tc"), "a b c");
        let long = "é".repeat(300);
        let cut = body_text(&long);
        assert_eq!(cut.chars().count(), MAX_BODY + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn the_title_counts_the_unread_ims_up_to_99_plus() {
        let t = "Aurora Viewer 0.8 (Dev)";
        assert_eq!(titled(t, 3, false), t, "off by default");
        assert_eq!(titled(t, 0, true), t);
        assert_eq!(titled(t, 3, true), "(3) Aurora Viewer 0.8 (Dev)");
        assert_eq!(titled(t, 99, true), "(99) Aurora Viewer 0.8 (Dev)");
        assert_eq!(titled(t, 100, true), "(99+) Aurora Viewer 0.8 (Dev)");
        assert_eq!(titled(&"é".repeat(300), 1, true).chars().count(), MAX_TITLE);
    }

    fn title_inputs(unread: usize, paused: bool, video_memory_full: bool) -> TitleInputs {
        TitleInputs {
            changes: 0,
            unread,
            gaming: false,
            paused,
            video_memory_full,
        }
    }

    #[test]
    fn account_title_uses_trimmed_single_line_login_names() {
        for last in ["", "  Resident ", "rEsIdEnT\0"] {
            assert_eq!(account_label("  Example  ", last).as_deref(), Some("Example"));
        }
        assert_eq!(
            account_label("  Zoë\t名\0  ", " Li\u{2028}nden\r\n ").as_deref(),
            Some("Zoë 名 Li nden")
        );
        assert_eq!(account_label("\0\u{1b}\t ", "Linden"), None);
        assert_eq!(account_label("", "Linden"), None);
        assert_eq!(account_label("Example", "Linden").as_deref(), Some("Example Linden"));
    }

    // the expected titles are written with the catalogue's own words, whatever
    // the language of the PC that runs the tests

    #[test]
    fn account_title_keeps_the_catalogue_s_order_and_the_profile() {
        let separator = aurora_i18n::tr!("window-title-account-separator");
        let tag = "Test account-title [AUTOMATION - DO NOT TOUCH]";
        let base = crate::cli::title_with(Some(tag), "debugging", "1.2.3");
        let version = format!("1.2.3 ({})", aurora_i18n::tr!("common-debug"));
        let named = aurora_i18n::tr!("cli-aurora-viewer-2", version = version, t = tag);
        let paused = aurora_i18n::tr!("busy-pause-window-title", title = format!("(99+) {named}{separator}Zoë 名"));
        assert_eq!(
            title_inputs(100, true, true).compose(&base, Some("Zoë 名")),
            aurora_i18n::tr!("video-memory-full-window-title", title = paused)
        );
        for (profile, suffix) in [("ci", " (CI)"), ("release", " (Release)"), ("debug", " (Dev)"), ("other", "")] {
            let base = crate::cli::title_with(None, profile, "1.2.3");
            let plain = aurora_i18n::tr!("cli-aurora-viewer", version = format!("1.2.3{suffix}"));
            assert_eq!(
                title_inputs(0, false, false).compose(&base, Some("例")),
                format!("{plain}{separator}例")
            );
        }
    }

    #[test]
    fn gaming_mode_is_said_after_the_account_in_the_pause_s_place() {
        let base = crate::cli::title_with(None, "release", "1.2.3");
        for account in [Some("Example"), None] {
            let gaming = aurora_i18n::tr!("gaming-mode-window-title", title = format!("(2) {}", base.render(account)));
            let shown = aurora_i18n::tr!("video-memory-full-window-title", title = gaming);
            for paused in [false, true] {
                let inputs = TitleInputs {
                    gaming: true,
                    ..title_inputs(2, paused, true)
                };
                assert_eq!(inputs.compose(&base, account), shown);
            }
        }
    }

    #[test]
    fn account_title_budgets_only_the_account_even_with_prefix_and_statuses() {
        let separator = aurora_i18n::tr!("window-title-account-separator");
        let name = "名".repeat(MAX_TITLE);
        for unread in [0, 1, 99, 100] {
            for (paused, full) in [(false, false), (true, false), (false, true), (true, true)] {
                let inputs = title_inputs(unread, paused, full);
                let base = crate::cli::title_with(Some("Test [AUTOMATION - DO NOT TOUCH]"), "debug", "1.2.3");
                let composed = inputs.compose(&base, Some(&name));
                assert_eq!(composed.chars().count(), MAX_TITLE);
                assert!(composed.contains(&format!("[AUTOMATION - DO NOT TOUCH]{separator}名")));
                assert!(composed.ends_with(&inputs.annotate("名…".into())));
                let tag = "é".repeat(MAX_TITLE);
                let overlong = crate::cli::title_with(Some(&tag), "debug", "1.2.3");
                assert_eq!(inputs.compose(&overlong, Some("Example")), inputs.compose(&overlong, None));
            }
        }
        let inputs = title_inputs(0, false, false);
        let overhead = crate::cli::title_with(Some(""), "debug", "1.2.3").render(Some("")).chars().count();
        for (room, shown) in [(0, None), (1, None), (2, Some("名…")), (3, Some("名名名"))] {
            let tag = "é".repeat(MAX_TITLE - overhead - room);
            let base = crate::cli::title_with(Some(&tag), "debug", "1.2.3");
            assert_eq!(inputs.compose(&base, Some("名名名")), base.render(shown));
        }
    }

    #[test]
    fn the_account_goes_in_as_it_is_wherever_the_catalogue_puts_the_title() {
        assert_eq!(
            place_account("[Pause] A - \0", "L$ Example").as_deref(),
            Some("[Pause] A - L$ Example")
        );
        assert_eq!(place_account("A \0 | A \0", "Example").as_deref(), Some("A Example | A Example"));
        let twice = place_account("A \0 | A \0", &"名".repeat(MAX_TITLE)).unwrap();
        assert!(twice.chars().count() <= MAX_TITLE && twice.ends_with("名…"));
    }

    #[test]
    fn account_title_cache_tracks_the_session_inputs_and_native_window() {
        let mut title = MainTitle::default();
        let first = WindowId::from(1u64);
        let replacement = WindowId::from(2u64);
        let separator = aurora_i18n::tr!("window-title-account-separator");
        let inputs = title_inputs(0, false, false);
        let mut writes = Vec::new();
        let mut record = |s: &str| writes.push(s.to_owned());
        title.update(first, inputs, &mut record);
        title.set_account(account_label("Example", "Resident"));
        title.update(first, inputs, &mut record);
        title.update(first, inputs, |_| panic!("unchanged title on the same window"));
        title.update(replacement, inputs, &mut record);
        title.update(replacement, title_inputs(1, true, true), &mut record);
        title.set_account(None);
        title.update(replacement, inputs, &mut record);
        title.set_account(account_label("Other", "Linden"));
        title.update(replacement, inputs, &mut record);
        assert_eq!(writes.len(), 6);
        assert_eq!(writes[1], writes[2]);
        assert!(writes[1].ends_with(&format!("{separator}Example")));
        assert!(writes[3].starts_with("(1) ") && writes[3].contains(&format!("{separator}Example")));
        assert_eq!(writes[0], writes[4]);
        assert!(writes[5].ends_with(&format!("{separator}Other Linden")) && !writes[5].contains("Example"));
    }
}
