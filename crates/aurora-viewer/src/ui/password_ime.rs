// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] llui/lllineeditor.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llui/lllineeditor.cpp, llwindow/llwindowwin32.cpp,
//   newview/fspanellogin.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The system's input method (IME) stays off while a masked password field
//! has the keyboard, as in LLLineEditor::updateAllowingLanguageInput (Second
//! Life viewer and Firestorm, indra/llui/lllineeditor.cpp, originally LGPL
//! 2.1): a field that draws dots (`mDrawAsterixes`) turns language input off,
//! and LLWindowWin32::allowLanguageTextInput closes the IME, so the keys reach
//! the field as they are. Shown in clear with the eye button
//! (FSPanelLogin::syncShowHidePasswordButton), the field is an ordinary one
//! again and the IME comes back.
//!
//! egui asks for a masked field with `IMEPurpose::Password`, which egui-winit
//! hands to winit's `set_ime_purpose`; winit ignores that purpose on Windows,
//! so a Japanese, Chinese or Korean IME in full-width mode typed `：）` for
//! `:)` behind the dots, and the grid refused the password (#4383). Without
//! an IME request, egui-winit calls `set_ime_allowed(false)` instead, which
//! takes the IME off the window on every system. Firestorm keeps the IME in
//! password fields on Linux only because SDL2 cannot turn it off; winit can,
//! so Aurora turns it off everywhere, like the Second Life viewer.

use egui::{IMEPurpose, PlatformOutput};

/// Drops the IME request of a masked password field from a pass's output,
/// before egui-winit applies it to the window. Every other request (an
/// ordinary field, a password shown in clear) is left as it is.
pub fn apply(output: &mut PlatformOutput) {
    if output.ime.as_ref().is_some_and(|ime| ime.purpose == IMEPurpose::Password) {
        output.ime = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One pass with a focused single-line field, masked or not: the IME
    /// purpose egui asked for, and the output as egui-winit would get it.
    fn pass(masked: bool) -> (Option<IMEPurpose>, PlatformOutput) {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("password_ime_field");
        let mut text = String::from("synthetic");
        let mut run = |ctx: &egui::Context| {
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(id).password(masked));
            }))
        };
        run(&ctx);
        ctx.memory_mut(|m| m.request_focus(id));
        let mut output = run(&ctx).platform_output;
        let asked = output.ime.as_ref().map(|ime| ime.purpose);
        apply(&mut output);
        (asked, output)
    }

    #[test]
    fn a_masked_password_field_turns_the_input_method_off() {
        let (asked, output) = pass(true);
        assert_eq!(asked, Some(IMEPurpose::Password));
        assert!(output.ime.is_none());
    }

    #[test]
    fn a_password_shown_in_clear_and_other_fields_keep_the_input_method() {
        let (asked, output) = pass(false);
        assert_eq!(asked, Some(IMEPurpose::Normal));
        let ime = output.ime.expect("a focused ordinary field keeps its input method");
        assert_eq!(ime.purpose, IMEPurpose::Normal);
    }

    #[test]
    fn no_request_stays_none() {
        let mut output = PlatformOutput::default();
        apply(&mut output);
        assert!(output.ime.is_none());
    }
}
