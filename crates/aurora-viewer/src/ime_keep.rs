// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llwindow/llwindowwin32.cpp, llwindow/llwindowwin32.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

#![cfg_attr(not(windows), allow(dead_code))]

//! The input method (IME) kept attached to each window on Windows, opened
//! and closed instead of attached and detached (#2161).
//!
//! egui-winit asks winit to allow the IME while a text field has the
//! keyboard and to refuse it otherwise, and turns egui's "interrupt the
//! composition" into a refusal followed by an allowance. winit 0.30 does
//! each of these with `ImmAssociateContextEx`, which changes the IME
//! context of the window. With the Windows On-Screen Keyboard's text
//! prediction on, every such change is followed by a run of accessibility
//! requests (`WM_GETOBJECT`) from another process, sent one after the other;
//! the viewer's thread answers them between two frames only, and the mouse
//! pointer freezes for 50 to 380 ms at each click into or between fields.
//!
//! Like the Second Life viewer, Firestorm and Alchemy, whose
//! `LLWindowWin32::allowLanguageTextInput` is the same code in all three
//! (followed here from the Second Life viewer, indra/llwindow/
//! llwindowwin32.cpp, originally LGPL 2.1), the window keeps its context:
//! winit is told to allow the IME from the first field on, and when no
//! field has the keyboard an IME keyboard layout is closed instead
//! (conversion mode NOCONVERSION, open status off), after its open status
//! and conversion mode are saved; they are put back when a field takes the
//! keyboard again with the same layout. With a layout that is not an IME,
//! nothing is called. egui's interrupt reaches winit only while a
//! composition is in progress, where it still cancels it.
//!
//! Two deliberate differences, both stricter than all three viewers so that
//! WASD and the arrows always move the avatar, as when the IME was detached:
//! while no field has the keyboard, an IME found open at any frame is
//! closed again (an IME layout chosen with Win+Space, the Korean IME's own
//! on/off key), where they close it only when the field lets go; and a
//! composition in progress when the field lets go is cancelled, as the
//! detached IME did, where they complete it (`interruptLanguageTextInput`).
//! An IME layout that opens while no field has the keyboard is kept as the
//! state to give the next field, when none was kept on leaving.
//!
//! A masked password field is the exception: the IME is off there, as
//! `ui/password_ime.rs` asks (#4383), detached by winit rather than kept
//! attached and closed, so that its own on/off key cannot open it behind
//! the dots; nothing is kept until the next ordinary field. `ime_keep`
//! runs before `password_ime::apply`, which would otherwise hide that
//! request from it.
//!
//! Applied to the viewer's own window (`App`) and to each window of the
//! interface outside it (`outside.rs`), each with its own state. Linux and
//! macOS keep egui-winit's handling.

use egui::output::IMEOutput;

/// An IME's open status and conversion mode, as saved and put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub open: bool,
    pub conversion: u32,
    pub sentence: u32,
}

/// The state saved for the next field, with the layout it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Saved {
    layout: isize,
    status: Status,
}

/// What the state machine asks of one window's IME (`win32::Window`; a fake
/// in the tests).
pub trait Imm {
    /// The keyboard layout of the window's thread, and whether it is an IME
    /// (`GetKeyboardLayout`, `ImmIsIME`).
    fn layout(&mut self) -> (isize, bool);
    /// The IME's status (None when the window has no context).
    fn status(&mut self) -> Option<Status>;
    /// Cancel a composition in progress first when `cancel`, then close:
    /// conversion mode NOCONVERSION (the sentence mode kept), open status off.
    fn close(&mut self, sentence: u32, cancel: bool);
    /// Put a saved status back.
    fn restore(&mut self, status: Status);
}

/// One window's IME, frame after frame.
#[derive(Debug, Default)]
pub struct ImeKeep {
    /// The last request of a field: what egui-winit is handed while none
    /// has the keyboard, so that winit keeps the IME allowed. None before
    /// the first field: winit still has the IME detached, as at creation.
    last: Option<IMEOutput>,
    /// A field had the keyboard at the last frame.
    field: bool,
    /// A composition is in progress (winit's `Ime::Preedit` with text).
    preedit: bool,
    saved: Option<Saved>,
    /// A masked password field had the keyboard at the last frame (only to
    /// log the change).
    password: bool,
}

impl ImeKeep {
    /// One IME event of the window, before egui reads it.
    pub fn on_ime(&mut self, ime: &winit::event::Ime) {
        use winit::event::Ime;
        match ime {
            Ime::Preedit(text, _) => self.preedit = !text.is_empty(),
            Ime::Commit(_) | Ime::Disabled => self.preedit = false,
            Ime::Enabled => {}
        }
    }

    /// The frame's IME request of the window (`PlatformOutput::ime`), just
    /// before egui-winit applies it; `imm` is asked only with a layout that
    /// may be an IME.
    pub fn frame(&mut self, imm: &mut impl Imm, ime: &mut Option<IMEOutput>) {
        // a masked password field has no input method at all (#4383,
        // ui/password_ime.rs): egui-winit is handed no request, so winit
        // detaches the IME and its on/off key cannot open it there, and
        // nothing is kept for the frames after; the next field attaches it
        // again and is kept from there
        if ime.as_ref().is_some_and(|request| request.purpose == egui::IMEPurpose::Password) {
            if !std::mem::replace(&mut self.password, true) {
                log::debug!("ime: off in a masked password field");
            }
            *ime = None;
            self.last = None;
            self.field = false;
            self.preedit = false;
            return;
        }
        self.password = false;
        // the interrupt is an association toggle in winit: only for a
        // composition there is to end
        if let Some(request) = ime.as_mut()
            && !self.preedit
        {
            request.should_interrupt_composition = false;
        }
        if let Some(request) = *ime {
            if !self.field
                && let Some(saved) = self.saved.take()
                && imm.layout().0 == saved.layout
            {
                imm.restore(saved.status);
            }
            self.last = Some(request);
            self.field = true;
            return;
        }
        let leaving = std::mem::replace(&mut self.field, false);
        let Some(last) = self.last else {
            return;
        };
        *ime = Some(IMEOutput {
            should_interrupt_composition: false,
            ..last
        });
        let (layout, is_ime) = imm.layout();
        if !is_ime {
            if leaving {
                // (LLWindowWin32: sWinIMEOpened is false for such a layout)
                self.saved = None;
            }
            return;
        }
        let Some(status) = imm.status() else {
            return;
        };
        if leaving {
            self.saved = status.open.then_some(Saved { layout, status });
        } else if status.open && self.saved.is_none_or(|s| s.layout != layout) {
            // a layout chosen, or an IME opened, while no field has the keyboard
            self.saved = Some(Saved { layout, status });
        }
        if status.open || (leaving && self.preedit) {
            imm.close(status.sentence, leaving && self.preedit);
            self.preedit = false;
        }
    }
}

/// The calls on a real window.
#[cfg(windows)]
pub mod win32 {
    use super::{Imm, Status};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::Ime::{
        CPS_CANCEL, IME_CMODE_NOCONVERSION, ImmGetContext, ImmGetConversionStatus, ImmGetOpenStatus, ImmIsIME, ImmNotifyIME,
        ImmReleaseContext, ImmSetConversionStatus, ImmSetOpenStatus, NI_COMPOSITIONSTR,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// One window, for one frame.
    pub struct Window(HWND);

    impl Window {
        pub fn of(window: &winit::window::Window) -> Option<Window> {
            match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(handle) => Some(Window(handle.hwnd.get() as HWND)),
                _ => None,
            }
        }

        /// `f` with the window's input context, released after.
        fn with_context<T>(&self, f: impl FnOnce(windows_sys::Win32::UI::Input::Ime::HIMC) -> T) -> Option<T> {
            // SAFETY: `self.0` is a live window of this thread (the frame's);
            // the context it returns is released below, on the same window.
            let himc = unsafe { ImmGetContext(self.0) };
            if himc.is_null() {
                return None;
            }
            let out = f(himc);
            // SAFETY: the context taken above for this window.
            unsafe { ImmReleaseContext(self.0, himc) };
            Some(out)
        }
    }

    impl Imm for Window {
        fn layout(&mut self) -> (isize, bool) {
            // SAFETY: 0 asks for the calling thread's layout; ImmIsIME
            // takes any layout handle.
            let hkl = unsafe { GetKeyboardLayout(0) };
            (hkl as isize, unsafe { ImmIsIME(hkl) } != 0)
        }

        fn status(&mut self) -> Option<Status> {
            self.with_context(|himc| {
                let (mut conversion, mut sentence) = (0u32, 0u32);
                // SAFETY: `himc` is the window's live context; the two
                // pointers are live u32s the call writes.
                let read = unsafe { ImmGetConversionStatus(himc, &mut conversion, &mut sentence) } != 0;
                let open = unsafe { ImmGetOpenStatus(himc) } != 0;
                read.then_some(Status {
                    open,
                    conversion,
                    sentence,
                })
            })
            .flatten()
        }

        fn close(&mut self, sentence: u32, cancel: bool) {
            let closed = self.with_context(|himc| {
                // SAFETY: `himc` is the window's live context.
                unsafe {
                    if cancel {
                        ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                    }
                    // (both: some IMEs follow one, some the other, as
                    // LLWindowWin32::allowLanguageTextInput says)
                    ImmSetConversionStatus(himc, IME_CMODE_NOCONVERSION, sentence);
                    ImmSetOpenStatus(himc, 0);
                }
            });
            log::debug!(
                "ime: closed while no field has the keyboard ({})",
                if closed.is_some() { "done" } else { "no context" }
            );
        }

        fn restore(&mut self, status: Status) {
            let restored = self.with_context(|himc| {
                // SAFETY: `himc` is the window's live context.
                unsafe {
                    ImmSetOpenStatus(himc, i32::from(status.open));
                    ImmSetConversionStatus(himc, status.conversion, status.sentence);
                }
            });
            log::debug!(
                "ime: put back for the field ({})",
                if restored.is_some() { "done" } else { "no context" }
            );
        }
    }

    /// `keep`'s frame on `window`'s request.
    pub fn frame(keep: &mut super::ImeKeep, window: &winit::window::Window, ime: &mut Option<egui::output::IMEOutput>) {
        if let Some(mut imm) = Window::of(window) {
            keep.frame(&mut imm, ime);
        }
    }
}

#[cfg(test)]
#[path = "ime_keep_tests.rs"]
mod tests;
