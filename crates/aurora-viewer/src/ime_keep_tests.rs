// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llwindow/llwindowwin32.cpp, llwindow/llwindowwin32.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The state machine of `ime_keep.rs` against a fake IME.

use super::*;
use winit::event::Ime;

const ENGLISH: isize = 0x0409_0409;
const JAPANESE: isize = 0xE001_0411_u32 as isize;
const KOREAN: isize = 0xE001_0412_u32 as isize;
/// IME_CMODE_NATIVE | FULLSHAPE: a Japanese IME typing hiragana.
const HIRAGANA: u32 = 0x0001 | 0x0008;
const NOCONVERSION: u32 = 0x0100;

/// A fake IME: the layout of the thread, the window context's status, and
/// every call made.
#[derive(Debug)]
struct Fake {
    layout: isize,
    status: Status,
    calls: Vec<&'static str>,
}

impl Fake {
    fn new(layout: isize, open: bool) -> Fake {
        Fake {
            layout,
            status: Status {
                open,
                conversion: HIRAGANA,
                sentence: 8,
            },
            calls: Vec::new(),
        }
    }
}

impl Imm for Fake {
    fn layout(&mut self) -> (isize, bool) {
        (self.layout, self.layout != ENGLISH)
    }

    fn status(&mut self) -> Option<Status> {
        Some(self.status)
    }

    fn close(&mut self, sentence: u32, cancel: bool) {
        self.calls.push(if cancel { "cancel+close" } else { "close" });
        self.status = Status {
            open: false,
            conversion: NOCONVERSION,
            sentence,
        };
    }

    fn restore(&mut self, status: Status) {
        self.calls.push("restore");
        self.status = status;
    }
}

fn field(interrupt: bool) -> Option<IMEOutput> {
    Some(IMEOutput {
        purpose: egui::IMEPurpose::Normal,
        rect: egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(200.0, 24.0)),
        cursor_rect: egui::Rect::from_min_size(egui::pos2(14.0, 22.0), egui::vec2(1.0, 20.0)),
        should_interrupt_composition: interrupt,
    })
}

/// One frame: what egui-winit is handed.
fn frame(keep: &mut ImeKeep, imm: &mut Fake, request: Option<IMEOutput>) -> Option<IMEOutput> {
    let mut ime = request;
    keep.frame(imm, &mut ime);
    ime
}

/// egui's interrupt (a click on or between fields) reaches winit only while a
/// composition is in progress: otherwise it would detach and attach the IME
/// for nothing (#2161).
#[test]
fn an_interrupt_without_a_composition_is_dropped_and_kept_during_one() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(ENGLISH, false));
    let out = frame(&mut keep, &mut imm, field(true)).expect("a field's request");
    assert!(!out.should_interrupt_composition);
    keep.on_ime(&Ime::Preedit("か".into(), Some((0, 3))));
    assert!(
        frame(&mut keep, &mut imm, field(true))
            .expect("a field's request")
            .should_interrupt_composition
    );
    keep.on_ime(&Ime::Commit("か".into()));
    assert!(
        !frame(&mut keep, &mut imm, field(true))
            .expect("a field's request")
            .should_interrupt_composition
    );
    // an empty preedit is no composition
    keep.on_ime(&Ime::Preedit(String::new(), None));
    assert!(
        !frame(&mut keep, &mut imm, field(true))
            .expect("a field's request")
            .should_interrupt_composition
    );
}

/// No field yet: egui-winit is handed nothing, winit keeps the IME detached
/// as at the window's creation, and no IME call is made.
#[test]
fn before_the_first_field_nothing_is_handed_on_or_called() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(JAPANESE, true));
    assert_eq!(frame(&mut keep, &mut imm, None), None);
    assert!(imm.calls.is_empty());
}

/// Once a field had the keyboard, the frames without one hand egui-winit the
/// last request (without an interrupt), so that winit never detaches the IME;
/// a layout that is not an IME is left alone, like LLWindowWin32.
#[test]
fn without_a_field_the_last_request_is_handed_on_and_a_plain_layout_is_left_alone() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(ENGLISH, false));
    let request = field(false);
    frame(&mut keep, &mut imm, request);
    assert_eq!(frame(&mut keep, &mut imm, None), request);
    assert_eq!(frame(&mut keep, &mut imm, None), request);
    assert!(imm.calls.is_empty(), "nothing called for a plain layout: {:?}", imm.calls);
}

/// Leaving a field with an IME open closes it (NOCONVERSION, open off) after
/// saving its state, and the next field gets it back as it was.
#[test]
fn an_open_ime_is_closed_when_the_field_lets_go_and_put_back_for_the_next() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(JAPANESE, true));
    frame(&mut keep, &mut imm, field(false));
    frame(&mut keep, &mut imm, None);
    assert_eq!(imm.calls, ["close"]);
    assert!(!imm.status.open);
    assert_eq!(imm.status.conversion, NOCONVERSION);
    // the world: WASD reaches the avatar, nothing more is called
    frame(&mut keep, &mut imm, None);
    assert_eq!(imm.calls, ["close"]);
    frame(&mut keep, &mut imm, field(false));
    assert_eq!(imm.calls, ["close", "restore"]);
    assert_eq!(
        imm.status,
        Status {
            open: true,
            conversion: HIRAGANA,
            sentence: 8
        }
    );
    // a field kept from frame to frame: nothing more
    frame(&mut keep, &mut imm, field(false));
    assert_eq!(imm.calls, ["close", "restore"]);
}

/// An IME left closed is not opened for the next field.
#[test]
fn a_closed_ime_stays_closed_for_the_next_field() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(JAPANESE, false));
    frame(&mut keep, &mut imm, field(false));
    frame(&mut keep, &mut imm, None);
    frame(&mut keep, &mut imm, field(false));
    assert!(imm.calls.is_empty(), "{:?}", imm.calls);
    assert!(!imm.status.open);
}

/// The Korean IME's own on/off key pressed in the world opens it again: it
/// is closed at the next frame, so that WASD still moves the avatar (stricter
/// than the Second Life viewer, Firestorm and Alchemy), and the state kept on
/// leaving the field stays the one put back.
#[test]
fn an_ime_opened_in_the_world_is_closed_again_at_the_next_frame() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(KOREAN, false));
    frame(&mut keep, &mut imm, field(false));
    frame(&mut keep, &mut imm, None);
    assert!(imm.calls.is_empty());
    imm.status.open = true; // the Hangul key
    frame(&mut keep, &mut imm, None);
    assert_eq!(imm.calls, ["close"]);
    assert!(!imm.status.open);
    // opened in the world with nothing kept on leaving: the next field gets it open
    frame(&mut keep, &mut imm, field(false));
    assert_eq!(imm.calls, ["close", "restore"]);
    assert!(imm.status.open);
    // left open, toggled off and on again in the world: the state on leaving stays
    frame(&mut keep, &mut imm, None);
    imm.status.open = true;
    imm.status.conversion = 0;
    frame(&mut keep, &mut imm, None);
    frame(&mut keep, &mut imm, field(false));
    assert_eq!(imm.status.conversion, HIRAGANA);
}

/// Win+Space to an IME layout while no field has the keyboard: an IME that
/// opens is closed at once and kept for the next field; back on a plain
/// layout, nothing is put back (the saved state belongs to the other layout).
#[test]
fn a_layout_switched_in_the_world_is_closed_and_restored_only_for_its_own_layout() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(ENGLISH, false));
    frame(&mut keep, &mut imm, field(false));
    frame(&mut keep, &mut imm, None);
    imm.layout = JAPANESE;
    imm.status.open = true;
    frame(&mut keep, &mut imm, None);
    assert_eq!(imm.calls, ["close"]);
    frame(&mut keep, &mut imm, field(false));
    assert_eq!(imm.calls, ["close", "restore"]);
    assert!(imm.status.open);
    // left open on Japanese, switched back to English in the world: nothing
    // put back for the English field
    frame(&mut keep, &mut imm, None);
    imm.layout = ENGLISH;
    frame(&mut keep, &mut imm, None);
    frame(&mut keep, &mut imm, field(false));
    assert_eq!(imm.calls, ["close", "restore", "close"]);
}

/// Win+Space while a field has the keyboard: the IME works in the field as
/// the system gives it; whether it is closed on leaving is decided with the
/// layout of that moment, like LLWindowWin32::allowLanguageTextInput.
#[test]
fn a_layout_switched_in_a_field_is_decided_when_the_field_lets_go() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(ENGLISH, false));
    frame(&mut keep, &mut imm, field(false));
    imm.layout = JAPANESE;
    imm.status.open = true;
    frame(&mut keep, &mut imm, field(false));
    assert!(imm.calls.is_empty());
    frame(&mut keep, &mut imm, None);
    assert_eq!(imm.calls, ["close"]);
    // the other way: an IME layout left for a plain one inside the field
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(JAPANESE, true));
    frame(&mut keep, &mut imm, field(false));
    imm.layout = ENGLISH;
    frame(&mut keep, &mut imm, None);
    assert!(imm.calls.is_empty(), "{:?}", imm.calls);
}

/// A composition in progress when the field lets go is cancelled before the
/// IME closes, as the detached IME discarded it.
#[test]
fn a_composition_in_progress_is_cancelled_when_the_field_lets_go() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(JAPANESE, true));
    frame(&mut keep, &mut imm, field(false));
    keep.on_ime(&Ime::Preedit("かな".into(), Some((0, 6))));
    frame(&mut keep, &mut imm, None);
    assert_eq!(imm.calls, ["cancel+close"]);
    // the next interrupt finds no composition
    assert!(
        !frame(&mut keep, &mut imm, field(true))
            .expect("a field's request")
            .should_interrupt_composition
    );
}

fn password() -> Option<IMEOutput> {
    field(false).map(|request| IMEOutput {
        purpose: egui::IMEPurpose::Password,
        ..request
    })
}

/// A masked password field has no input method at all (#4383): egui-winit
/// is handed no request, so winit detaches the IME and its on/off key
/// cannot open it; it is not kept attached and closed as for the world.
/// The next ordinary field attaches it again and is kept from there.
#[test]
fn a_masked_password_field_turns_the_ime_off_and_keeps_nothing() {
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(JAPANESE, true));
    // from a chat field to the password field, then to the world
    frame(&mut keep, &mut imm, field(false));
    assert_eq!(frame(&mut keep, &mut imm, password()), None, "off in the field");
    assert_eq!(frame(&mut keep, &mut imm, password()), None);
    assert_eq!(frame(&mut keep, &mut imm, None), None, "not attached again after it");
    assert!(imm.calls.is_empty(), "detached, never closed: {:?}", imm.calls);
    // the next chat field: attached and kept as before
    assert!(frame(&mut keep, &mut imm, field(false)).is_some());
    assert!(frame(&mut keep, &mut imm, None).is_some(), "kept attached");
    assert_eq!(imm.calls, ["close"]);
    // a password field first of all: nothing handed on, nothing called
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(KOREAN, true));
    assert_eq!(frame(&mut keep, &mut imm, password()), None);
    assert_eq!(frame(&mut keep, &mut imm, None), None);
    assert!(imm.calls.is_empty());
    // a composition left in the chat field does not reach the password field
    let (mut keep, mut imm) = (ImeKeep::default(), Fake::new(JAPANESE, true));
    frame(&mut keep, &mut imm, field(false));
    keep.on_ime(&Ime::Preedit("かな".into(), Some((0, 6))));
    assert_eq!(frame(&mut keep, &mut imm, password()), None);
    assert!(
        !frame(&mut keep, &mut imm, field(true))
            .expect("a field's request")
            .should_interrupt_composition
    );
}
