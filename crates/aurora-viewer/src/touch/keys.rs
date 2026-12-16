//! A tablet's keyboard, read by the viewer itself where winit 0.30 stops
//! (`ios/keyboard.rs`): the keys of a hardware keyboard by their USB HID
//! usage, which of them the system's text input keeps and which come to the
//! viewer as keys, their repeat while held, and the text input's own
//! offsets. The rules only: nothing here talks to UIKit, so they are tested
//! on every system.

use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, SmolStr};

/// A key of a hardware keyboard: where it is (`code`, `location`) and, for
/// a key that types no character, what it does (`named`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HidKey {
    pub code: KeyCode,
    pub named: Option<NamedKey>,
    pub location: KeyLocation,
}

const fn key(code: KeyCode, named: Option<NamedKey>, location: KeyLocation) -> Option<HidKey> {
    Some(HidKey { code, named, location })
}

const LETTERS: [KeyCode; 26] = [
    KeyCode::KeyA,
    KeyCode::KeyB,
    KeyCode::KeyC,
    KeyCode::KeyD,
    KeyCode::KeyE,
    KeyCode::KeyF,
    KeyCode::KeyG,
    KeyCode::KeyH,
    KeyCode::KeyI,
    KeyCode::KeyJ,
    KeyCode::KeyK,
    KeyCode::KeyL,
    KeyCode::KeyM,
    KeyCode::KeyN,
    KeyCode::KeyO,
    KeyCode::KeyP,
    KeyCode::KeyQ,
    KeyCode::KeyR,
    KeyCode::KeyS,
    KeyCode::KeyT,
    KeyCode::KeyU,
    KeyCode::KeyV,
    KeyCode::KeyW,
    KeyCode::KeyX,
    KeyCode::KeyY,
    KeyCode::KeyZ,
];

const DIGITS: [KeyCode; 10] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::Digit0,
];

const PAD_DIGITS: [KeyCode; 10] = [
    KeyCode::Numpad1,
    KeyCode::Numpad2,
    KeyCode::Numpad3,
    KeyCode::Numpad4,
    KeyCode::Numpad5,
    KeyCode::Numpad6,
    KeyCode::Numpad7,
    KeyCode::Numpad8,
    KeyCode::Numpad9,
    KeyCode::Numpad0,
];

const F_KEYS: [(KeyCode, NamedKey); 24] = [
    (KeyCode::F1, NamedKey::F1),
    (KeyCode::F2, NamedKey::F2),
    (KeyCode::F3, NamedKey::F3),
    (KeyCode::F4, NamedKey::F4),
    (KeyCode::F5, NamedKey::F5),
    (KeyCode::F6, NamedKey::F6),
    (KeyCode::F7, NamedKey::F7),
    (KeyCode::F8, NamedKey::F8),
    (KeyCode::F9, NamedKey::F9),
    (KeyCode::F10, NamedKey::F10),
    (KeyCode::F11, NamedKey::F11),
    (KeyCode::F12, NamedKey::F12),
    (KeyCode::F13, NamedKey::F13),
    (KeyCode::F14, NamedKey::F14),
    (KeyCode::F15, NamedKey::F15),
    (KeyCode::F16, NamedKey::F16),
    (KeyCode::F17, NamedKey::F17),
    (KeyCode::F18, NamedKey::F18),
    (KeyCode::F19, NamedKey::F19),
    (KeyCode::F20, NamedKey::F20),
    (KeyCode::F21, NamedKey::F21),
    (KeyCode::F22, NamedKey::F22),
    (KeyCode::F23, NamedKey::F23),
    (KeyCode::F24, NamedKey::F24),
];

/// The key of a USB HID usage of the keyboard page (`UIKeyboardHIDUsage`),
/// or None for a usage the viewer has no use for.
pub fn hid_key(usage: isize) -> Option<HidKey> {
    use KeyLocation::{Left, Numpad, Right, Standard};
    let index = |first: isize| usize::try_from(usage - first).ok();
    match usage {
        0x04..=0x1D => key(LETTERS[index(0x04)?], None, Standard),
        0x1E..=0x27 => key(DIGITS[index(0x1E)?], None, Standard),
        0x28 => key(KeyCode::Enter, Some(NamedKey::Enter), Standard),
        0x29 => key(KeyCode::Escape, Some(NamedKey::Escape), Standard),
        0x2A => key(KeyCode::Backspace, Some(NamedKey::Backspace), Standard),
        0x2B => key(KeyCode::Tab, Some(NamedKey::Tab), Standard),
        0x2C => key(KeyCode::Space, Some(NamedKey::Space), Standard),
        0x2D => key(KeyCode::Minus, None, Standard),
        0x2E => key(KeyCode::Equal, None, Standard),
        0x2F => key(KeyCode::BracketLeft, None, Standard),
        0x30 => key(KeyCode::BracketRight, None, Standard),
        0x31 | 0x32 => key(KeyCode::Backslash, None, Standard),
        0x33 => key(KeyCode::Semicolon, None, Standard),
        0x34 => key(KeyCode::Quote, None, Standard),
        0x35 => key(KeyCode::Backquote, None, Standard),
        0x36 => key(KeyCode::Comma, None, Standard),
        0x37 => key(KeyCode::Period, None, Standard),
        0x38 => key(KeyCode::Slash, None, Standard),
        0x39 => key(KeyCode::CapsLock, Some(NamedKey::CapsLock), Standard),
        0x3A..=0x45 => {
            let (code, named) = F_KEYS[index(0x3A)?];
            key(code, Some(named), Standard)
        }
        0x46 => key(KeyCode::PrintScreen, Some(NamedKey::PrintScreen), Standard),
        0x47 => key(KeyCode::ScrollLock, Some(NamedKey::ScrollLock), Standard),
        0x48 => key(KeyCode::Pause, Some(NamedKey::Pause), Standard),
        0x49 => key(KeyCode::Insert, Some(NamedKey::Insert), Standard),
        0x4A => key(KeyCode::Home, Some(NamedKey::Home), Standard),
        0x4B => key(KeyCode::PageUp, Some(NamedKey::PageUp), Standard),
        0x4C => key(KeyCode::Delete, Some(NamedKey::Delete), Standard),
        0x4D => key(KeyCode::End, Some(NamedKey::End), Standard),
        0x4E => key(KeyCode::PageDown, Some(NamedKey::PageDown), Standard),
        0x4F => key(KeyCode::ArrowRight, Some(NamedKey::ArrowRight), Standard),
        0x50 => key(KeyCode::ArrowLeft, Some(NamedKey::ArrowLeft), Standard),
        0x51 => key(KeyCode::ArrowDown, Some(NamedKey::ArrowDown), Standard),
        0x52 => key(KeyCode::ArrowUp, Some(NamedKey::ArrowUp), Standard),
        0x53 => key(KeyCode::NumLock, Some(NamedKey::NumLock), Numpad),
        0x54 => key(KeyCode::NumpadDivide, None, Numpad),
        0x55 => key(KeyCode::NumpadMultiply, None, Numpad),
        0x56 => key(KeyCode::NumpadSubtract, None, Numpad),
        0x57 => key(KeyCode::NumpadAdd, None, Numpad),
        0x58 => key(KeyCode::NumpadEnter, Some(NamedKey::Enter), Numpad),
        0x59..=0x62 => key(PAD_DIGITS[index(0x59)?], None, Numpad),
        0x63 => key(KeyCode::NumpadDecimal, None, Numpad),
        0x64 => key(KeyCode::IntlBackslash, None, Standard),
        0x65 => key(KeyCode::ContextMenu, Some(NamedKey::ContextMenu), Standard),
        0x67 => key(KeyCode::NumpadEqual, None, Numpad),
        0x68..=0x73 => {
            let (code, named) = F_KEYS[index(0x68)? + 12];
            key(code, Some(named), Standard)
        }
        0x85 => key(KeyCode::NumpadComma, None, Numpad),
        0x87 => key(KeyCode::IntlRo, None, Standard),
        0x89 => key(KeyCode::IntlYen, None, Standard),
        0x90 => key(KeyCode::Lang1, None, Standard),
        0x91 => key(KeyCode::Lang2, None, Standard),
        0xE0 => key(KeyCode::ControlLeft, Some(NamedKey::Control), Left),
        0xE1 => key(KeyCode::ShiftLeft, Some(NamedKey::Shift), Left),
        0xE2 => key(KeyCode::AltLeft, Some(NamedKey::Alt), Left),
        0xE3 => key(KeyCode::SuperLeft, Some(NamedKey::Super), Left),
        0xE4 => key(KeyCode::ControlRight, Some(NamedKey::Control), Right),
        0xE5 => key(KeyCode::ShiftRight, Some(NamedKey::Shift), Right),
        0xE6 => key(KeyCode::AltRight, Some(NamedKey::Alt), Right),
        0xE7 => key(KeyCode::SuperRight, Some(NamedKey::Super), Right),
        _ => None,
    }
}

impl HidKey {
    /// Shift, Control, Option or Command.
    pub fn is_modifier(self) -> bool {
        matches!(
            self.named,
            Some(NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super)
        )
    }
}

/// `UIKeyModifierFlags` as winit's modifiers: Option is Alt and Command is
/// Super, as winit names them on a Mac.
pub fn modifiers(flags: isize) -> ModifiersState {
    let mut state = ModifiersState::empty();
    for (bit, modifier) in [
        (1 << 17, ModifiersState::SHIFT),
        (1 << 18, ModifiersState::CONTROL),
        (1 << 19, ModifiersState::ALT),
        (1 << 20, ModifiersState::SUPER),
    ] {
        if flags & bit != 0 {
            state |= modifier;
        }
    }
    state
}

/// A shortcut's modifier: what turns a letter into a command.
fn commands(mods: ModifiersState) -> bool {
    mods.control_key() || mods.super_key()
}

fn printable(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

/// What a key says, as winit tells it on a computer: its logical key and
/// the text it types. `characters` is what the layout makes of it with the
/// modifiers, `bare` without them (UIKey's `characters` and
/// `charactersIgnoringModifiers`). A key under Control or Command types
/// nothing, and is named by its bare character, as the shortcuts read it.
pub fn logical(hid: HidKey, characters: &str, bare: &str, mods: ModifiersState) -> (Key, Option<SmolStr>) {
    let typing = !commands(mods);
    if let Some(named) = hid.named {
        let text = match named {
            NamedKey::Enter => Some("\r"),
            NamedKey::Tab => Some("\t"),
            NamedKey::Space if typing => Some(" "),
            _ => None,
        };
        return (Key::Named(named), text.map(SmolStr::new));
    }
    let shown = if typing && printable(characters) { characters } else { bare };
    if !printable(shown) {
        return (Key::Unidentified(winit::keyboard::NativeKey::Unidentified), None);
    }
    let text = (typing && printable(characters)).then(|| SmolStr::new(characters));
    (Key::Character(SmolStr::new(shown)), text)
}

/// Where a key of a hardware keyboard goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The system's text input: it types, composes and repeats it, and
    /// pastes (Command+V calls the view's `paste:`, which the system does
    /// not ask the user about).
    System,
    /// The viewer, as a key: its shortcuts, the fields' editing keys.
    Keys,
    /// Both: a modifier or Caps Lock, which the text input needs for
    /// capitals and the viewer for its shortcuts; Control or Command with
    /// Space, which also switch the keyboard's language.
    Both,
}

/// Where a key goes: everything to the system's text input while it
/// composes (its candidates take the arrows, Return and Escape), the keys
/// that type to it while a field is focused, and the rest to the viewer;
/// with no field focused, every key to the viewer.
pub fn route(editing: bool, composing: bool, hid: HidKey, mods: ModifiersState) -> Route {
    if composing {
        return Route::System;
    }
    if !editing {
        return Route::Keys;
    }
    if hid.is_modifier() || hid.code == KeyCode::CapsLock {
        return Route::Both;
    }
    if commands(mods) {
        let only = mods & !ModifiersState::SHIFT;
        let paste = hid.code == KeyCode::KeyV && (only == ModifiersState::SUPER || only == ModifiersState::CONTROL);
        return match hid.code {
            _ if paste => Route::System,
            KeyCode::Space => Route::Both,
            _ => Route::Keys,
        };
    }
    match hid.named {
        None | Some(NamedKey::Space) => Route::System,
        Some(_) => Route::Keys,
    }
}

/// Seconds before a held key repeats, then between its repeats: iPadOS's
/// own defaults for a hardware keyboard's typing.
pub const REPEAT_DELAY: f64 = 0.5;
pub const REPEAT_EVERY: f64 = 1.0 / 30.0;

/// The repeat of the last key held, as a computer's system makes it (UIKit
/// gives a press and a release, no repeat): one key at a time, the newest.
#[derive(Debug, Default)]
pub struct Repeat {
    held: Option<(isize, f64)>,
}

impl Repeat {
    /// A key went down at `now`; a modifier never repeats.
    pub fn press(&mut self, usage: isize, now: f64, repeats: bool) {
        self.held = repeats.then_some((usage, now + REPEAT_DELAY));
    }

    pub fn release(&mut self, usage: isize) {
        if self.held.is_some_and(|(held, _)| held == usage) {
            self.held = None;
        }
    }

    pub fn clear(&mut self) {
        self.held = None;
    }

    /// The key to repeat at `now`, once per repeat due (a late call gives
    /// one, not the ones it missed).
    pub fn due(&mut self, now: f64) -> Option<isize> {
        let (usage, next) = self.held?;
        if now < next {
            return None;
        }
        // a call later than one repeat starts the beat again from now
        let after = if now - next >= REPEAT_EVERY { now } else { next };
        self.held = Some((usage, after + REPEAT_EVERY));
        Some(usage)
    }
}

/// Spaces the hidden text view holds on each side of its caret between two
/// edits: the keyboard always has a character to delete and room to move
/// the caret with its space bar's trackpad.
pub const SIDE: usize = 16;

/// What the text view's document changes mean to the focused field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// A key, pressed and released this many times.
    Key(NamedKey, usize),
    /// Text typed, not composed.
    Text(String),
    /// The composition so far, and its selection as bytes.
    Preedit(String, Option<(usize, usize)>),
    /// The composition chosen, in place of its preedit.
    Commit(String),
}

/// The document the system's text input edits in the hidden text view:
/// spaces around the caret, the composition while there is one, and what
/// was typed since the last reset. Offsets are UTF-16 units, as UIKit's.
/// Every change says what it means to the focused field (`Out`); the
/// document goes back to its spaces between the system's calls (`reset`),
/// never during one, so that what the system reads back is what it wrote.
#[derive(Clone, Debug)]
pub struct Doc {
    text: Vec<u16>,
    sel: (usize, usize),
    marked: Option<(usize, usize)>,
    dirty: bool,
}

impl Default for Doc {
    fn default() -> Self {
        Self {
            text: vec![u16::from(b' '); 2 * SIDE],
            sel: (SIDE, SIDE),
            marked: None,
            dirty: false,
        }
    }
}

impl Doc {
    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn selection(&self) -> (usize, usize) {
        self.sel
    }

    pub fn marked(&self) -> Option<(usize, usize)> {
        self.marked
    }

    pub fn composing(&self) -> bool {
        self.marked.is_some()
    }

    fn clamp(&self, start: usize, end: usize) -> (usize, usize) {
        let end = end.min(self.text.len());
        (start.min(end), end)
    }

    pub fn text_in(&self, start: usize, end: usize) -> String {
        let (start, end) = self.clamp(start, end);
        String::from_utf16_lossy(&self.text[start..end])
    }

    /// Characters (not UTF-16 units) in a range: the keys that cover it.
    fn chars_in(&self, start: usize, end: usize) -> usize {
        let (start, end) = self.clamp(start, end);
        char::decode_utf16(self.text[start..end].iter().copied()).count()
    }

    fn splice(&mut self, start: usize, end: usize, text: &str) -> usize {
        let (start, end) = self.clamp(start, end);
        let units: Vec<u16> = text.encode_utf16().collect();
        let len = units.len();
        self.text.splice(start..end, units);
        self.dirty = true;
        start + len
    }

    /// The keyboard typed `text` (`insertText:`): the composition chosen if
    /// there is one, else text, or Return and Tab as keys.
    pub fn insert(&mut self, text: &str) -> Vec<Out> {
        if let Some((start, end)) = self.marked.take() {
            if let Some(key) = typed_key(text) {
                let chosen = self.text_in(start, end);
                self.sel = (end, end);
                self.dirty = true;
                return vec![Out::Commit(chosen), Out::Key(key, 1)];
            }
            let caret = self.splice(start, end, text);
            self.sel = (caret, caret);
            return vec![Out::Commit(text.to_owned())];
        }
        let (start, end) = self.sel;
        let caret = self.splice(start, end, text);
        self.sel = (caret, caret);
        match typed_key(text) {
            Some(key) => vec![Out::Key(key, 1)],
            None if text.is_empty() => Vec::new(),
            None => vec![Out::Text(text.to_owned())],
        }
    }

    /// The keyboard's delete key (`deleteBackward`): Backspace, always (the
    /// view says it has text, so the field's own text is what goes).
    pub fn delete_backward(&mut self) -> Vec<Out> {
        if let Some((start, end)) = self.marked {
            let mut composed: Vec<char> = self.text_in(start, end).chars().collect();
            composed.pop();
            let composed: String = composed.into_iter().collect();
            return self.set_marked(&composed, composed.encode_utf16().count(), 0);
        }
        let (start, end) = self.sel;
        let from = if start < end {
            start
        } else {
            // a character before the caret, both halves of a surrogate pair
            let back = match self.text.get(end.wrapping_sub(1)) {
                Some(unit) if (0xDC00..0xE000).contains(unit) && end >= 2 => 2,
                Some(_) => 1,
                None => 0,
            };
            end - back
        };
        self.splice(from, end, "");
        self.sel = (from, from);
        vec![Out::Key(NamedKey::Backspace, 1)]
    }

    /// The system replaced a range (dictation, a correction): the
    /// characters before the caret go with Backspace, those after with
    /// Delete, then the text is typed.
    pub fn replace(&mut self, start: usize, end: usize, text: &str) -> Vec<Out> {
        let mut out = Vec::new();
        if self.marked.is_some() {
            out.extend(self.unmark());
        }
        let (start, end) = self.clamp(start, end);
        let caret = self.sel.1;
        let back = self.chars_in(start, end.min(caret));
        let forward = self.chars_in(start.max(caret), end);
        if back > 0 {
            out.push(Out::Key(NamedKey::Backspace, back));
        }
        if forward > 0 {
            out.push(Out::Key(NamedKey::Delete, forward));
        }
        let caret = self.splice(start, end, text);
        self.sel = (caret, caret);
        match typed_key(text) {
            Some(key) => out.push(Out::Key(key, 1)),
            None if !text.is_empty() => out.push(Out::Text(text.to_owned())),
            None => {}
        }
        out
    }

    /// The composition changed (`setMarkedText:selectedRange:`): it takes
    /// the place of the last one, or of the selection; an empty one ends it.
    pub fn set_marked(&mut self, text: &str, sel_start: usize, sel_len: usize) -> Vec<Out> {
        let (start, end) = self.marked.unwrap_or(self.sel);
        let after = self.splice(start, end, text);
        if text.is_empty() {
            self.marked = None;
            self.sel = (start, start);
            return vec![Out::Preedit(String::new(), None)];
        }
        self.marked = Some((start, after));
        let sel_start = sel_start.min(after - start);
        let sel_end = (sel_start + sel_len).min(after - start);
        self.sel = (start + sel_start, start + sel_end);
        vec![Out::Preedit(text.to_owned(), utf16_bytes(text, sel_start, sel_end - sel_start))]
    }

    /// The composition is kept as it stands (`unmarkText`).
    pub fn unmark(&mut self) -> Vec<Out> {
        let Some((start, end)) = self.marked.take() else {
            return Vec::new();
        };
        self.sel = (end, end);
        self.dirty = true;
        vec![Out::Commit(self.text_in(start, end))]
    }

    /// The system moved the caret (`setSelectedTextRange:`, the space bar's
    /// trackpad): the field's caret follows with arrows. A selection the
    /// system makes is only kept for its reads.
    pub fn select(&mut self, start: usize, end: usize) -> Vec<Out> {
        let (start, end) = self.clamp(start, end);
        let caret = self.sel.1;
        self.sel = (start, end);
        if self.marked.is_some() || start != end || start == caret {
            return Vec::new();
        }
        self.dirty = true;
        if start > caret {
            vec![Out::Key(NamedKey::ArrowRight, self.chars_in(caret, start))]
        } else {
            vec![Out::Key(NamedKey::ArrowLeft, self.chars_in(start, caret))]
        }
    }

    /// The document changed since its spaces, and is not composing: time to
    /// put them back, between two calls of the system.
    pub fn needs_reset(&self) -> bool {
        self.dirty && self.marked.is_none()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The space bar's trackpad (`beginFloatingCursorAtPoint:`): the caret
/// follows the finger in steps of a character across and a line down,
/// as arrows.
#[derive(Debug, Default)]
pub struct Float {
    last: Option<(f64, f64)>,
    rest: (f64, f64),
}

impl Float {
    /// Points of the finger's way per character, and per line.
    pub const STEP: (f64, f64) = (8.0, 18.0);

    pub fn begin(&mut self, x: f64, y: f64) {
        *self = Self {
            last: Some((x, y)),
            rest: (0.0, 0.0),
        };
    }

    pub fn active(&self) -> bool {
        self.last.is_some()
    }

    /// Characters across and lines down since the last update.
    pub fn update(&mut self, x: f64, y: f64) -> (isize, isize) {
        let Some((lx, ly)) = self.last.replace((x, y)) else {
            return (0, 0);
        };
        let step = |rest: &mut f64, moved: f64, size: f64| {
            *rest += moved;
            let steps = (*rest / size).trunc();
            *rest -= steps * size;
            steps as isize
        };
        (
            step(&mut self.rest.0, x - lx, Self::STEP.0),
            step(&mut self.rest.1, y - ly, Self::STEP.1),
        )
    }

    pub fn end(&mut self) {
        *self = Self::default();
    }
}

/// The arrows that move a caret `across` characters and `down` lines.
pub fn float_keys(across: isize, down: isize) -> Vec<Out> {
    let mut out = Vec::new();
    let mut add = |n: isize, less: NamedKey, more: NamedKey| match n {
        0 => {}
        n if n < 0 => out.push(Out::Key(less, n.unsigned_abs())),
        n => out.push(Out::Key(more, n.unsigned_abs())),
    };
    add(across, NamedKey::ArrowLeft, NamedKey::ArrowRight);
    add(down, NamedKey::ArrowUp, NamedKey::ArrowDown);
    out
}

/// The key a tablet's keyboard types as a character: Return and Tab.
pub fn typed_key(text: &str) -> Option<NamedKey> {
    match text {
        "\n" | "\r" => Some(NamedKey::Enter),
        "\t" => Some(NamedKey::Tab),
        _ => None,
    }
}

/// A range of UTF-16 units of `text` (NSRange's), as the bytes winit's
/// composition gives; None when it falls inside a character.
pub fn utf16_bytes(text: &str, start: usize, len: usize) -> Option<(usize, usize)> {
    let byte_at = |units: usize| -> Option<usize> {
        let mut count = 0;
        for (byte, c) in text.char_indices() {
            if count == units {
                return Some(byte);
            }
            count += c.len_utf16();
            if count > units {
                return None;
            }
        }
        (count == units).then_some(text.len())
    };
    Some((byte_at(start)?, byte_at(start + len)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hid_usages_name_their_keys() {
        let a = hid_key(0x04).expect("a");
        assert_eq!((a.code, a.named), (KeyCode::KeyA, None));
        assert_eq!(hid_key(0x1D).map(|k| k.code), Some(KeyCode::KeyZ));
        assert_eq!(hid_key(0x27).map(|k| k.code), Some(KeyCode::Digit0));
        assert_eq!(hid_key(0x52).and_then(|k| k.named), Some(NamedKey::ArrowUp));
        assert_eq!(hid_key(0x45).and_then(|k| k.named), Some(NamedKey::F12));
        assert_eq!(hid_key(0x68).and_then(|k| k.named), Some(NamedKey::F13));
        assert_eq!(hid_key(0x73).and_then(|k| k.named), Some(NamedKey::F24));
        assert_eq!(
            hid_key(0x62).map(|k| (k.code, k.location)),
            Some((KeyCode::Numpad0, KeyLocation::Numpad))
        );
        assert_eq!(
            hid_key(0x58).map(|k| (k.code, k.named)),
            Some((KeyCode::NumpadEnter, Some(NamedKey::Enter)))
        );
        let command = hid_key(0xE7).expect("right command");
        assert_eq!((command.code, command.location), (KeyCode::SuperRight, KeyLocation::Right));
        assert!(command.is_modifier());
        assert!(!a.is_modifier());
        assert_eq!(hid_key(0x00), None);
        assert_eq!(hid_key(0x200), None);
    }

    #[test]
    fn modifier_flags_become_winits() {
        assert_eq!(modifiers(0), ModifiersState::empty());
        assert_eq!(modifiers(1 << 17), ModifiersState::SHIFT);
        assert_eq!(modifiers((1 << 18) | (1 << 20)), ModifiersState::CONTROL | ModifiersState::SUPER);
        assert_eq!(modifiers(1 << 19), ModifiersState::ALT);
        // Caps Lock and the numeric pad flag are no modifiers of winit's
        assert_eq!(modifiers((1 << 16) | (1 << 21)), ModifiersState::empty());
    }

    #[test]
    fn keys_say_what_they_type_and_shortcuts_type_nothing() {
        let a = hid_key(0x04).expect("a");
        let (key, text) = logical(a, "a", "a", ModifiersState::empty());
        assert_eq!((key, text.as_deref()), (Key::Character("a".into()), Some("a")));
        let (key, text) = logical(a, "A", "a", ModifiersState::SHIFT);
        assert_eq!((key, text.as_deref()), (Key::Character("A".into()), Some("A")));
        let (key, text) = logical(a, "\u{1}", "a", ModifiersState::CONTROL);
        assert_eq!((key, text), (Key::Character("a".into()), None));
        let (key, text) = logical(a, "a", "a", ModifiersState::SUPER | ModifiersState::SHIFT);
        assert_eq!((key, text), (Key::Character("a".into()), None));
        let enter = hid_key(0x28).expect("enter");
        let (key, text) = logical(enter, "\r", "\r", ModifiersState::empty());
        assert_eq!((key, text.as_deref()), (Key::Named(NamedKey::Enter), Some("\r")));
        let space = hid_key(0x2C).expect("space");
        assert_eq!(logical(space, " ", " ", ModifiersState::empty()).1.as_deref(), Some(" "));
        assert_eq!(logical(space, " ", " ", ModifiersState::CONTROL).1, None);
        let up = hid_key(0x52).expect("up");
        assert_eq!(logical(up, "", "", ModifiersState::empty()), (Key::Named(NamedKey::ArrowUp), None));
        // Option types its own characters, as on a Mac
        let e = hid_key(0x08).expect("e");
        assert_eq!(logical(e, "é", "e", ModifiersState::ALT).1.as_deref(), Some("é"));
    }

    #[test]
    fn a_focused_field_keeps_typing_and_composing_for_the_system() {
        let a = hid_key(0x04).expect("a");
        let v = hid_key(0x19).expect("v");
        let up = hid_key(0x52).expect("up");
        let enter = hid_key(0x28).expect("enter");
        let space = hid_key(0x2C).expect("space");
        let shift = hid_key(0xE1).expect("shift");
        let none = ModifiersState::empty();
        // no field: everything is the viewer's (walking, shortcuts)
        assert_eq!(route(false, false, a, none), Route::Keys);
        assert_eq!(route(false, false, up, none), Route::Keys);
        // a field: typing to the system, editing keys to the viewer
        assert_eq!(route(true, false, a, none), Route::System);
        assert_eq!(route(true, false, a, ModifiersState::SHIFT), Route::System);
        assert_eq!(route(true, false, space, none), Route::System);
        assert_eq!(route(true, false, up, none), Route::Keys);
        assert_eq!(route(true, false, enter, none), Route::Keys);
        assert_eq!(route(true, false, shift, none), Route::Both);
        assert_eq!(route(true, false, a, ModifiersState::SUPER), Route::Keys);
        // paste is the system's: it calls the view's paste: without asking
        assert_eq!(route(true, false, v, ModifiersState::SUPER), Route::System);
        assert_eq!(route(true, false, v, ModifiersState::CONTROL), Route::System);
        assert_eq!(route(true, false, v, ModifiersState::SUPER | ModifiersState::SHIFT), Route::System);
        // the language switch and Caps Lock reach the system and the viewer
        assert_eq!(route(true, false, space, ModifiersState::CONTROL), Route::Both);
        assert_eq!(route(true, false, hid_key(0x39).expect("caps"), none), Route::Both);
        assert_eq!(route(true, false, v, ModifiersState::SUPER | ModifiersState::ALT), Route::Keys);
        // composing: the candidates take every key
        for k in [a, up, enter, space] {
            assert_eq!(route(true, true, k, none), Route::System);
        }
    }

    #[test]
    fn a_held_key_repeats_after_a_delay_and_stops_on_release() {
        let mut r = Repeat::default();
        r.press(0x52, 10.0, true);
        assert_eq!(r.due(10.2), None);
        assert_eq!(r.due(10.0 + REPEAT_DELAY), Some(0x52));
        assert_eq!(r.due(10.0 + REPEAT_DELAY), None);
        assert_eq!(r.due(10.0 + REPEAT_DELAY + REPEAT_EVERY), Some(0x52));
        // late: one repeat, not every one missed
        assert_eq!(r.due(20.0), Some(0x52));
        assert_eq!(r.due(20.0), None);
        // the release of another key leaves it
        r.release(0x51);
        assert_eq!(r.due(21.0), Some(0x52));
        r.release(0x52);
        assert_eq!(r.due(30.0), None);
        // a modifier never repeats
        r.press(0xE1, 0.0, false);
        assert_eq!(r.due(5.0), None);
        // the focus gone to another view: the repeat stops at once
        r.press(0x2A, 40.0, true);
        r.clear();
        assert_eq!(r.due(41.0), None);
    }

    #[test]
    fn typing_and_deleting_say_text_and_keys() {
        let mut d = Doc::default();
        assert_eq!(d.insert("a"), vec![Out::Text("a".into())]);
        assert_eq!(d.selection(), (SIDE + 1, SIDE + 1));
        assert_eq!(d.insert("\n"), vec![Out::Key(NamedKey::Enter, 1)]);
        assert_eq!(d.insert("\t"), vec![Out::Key(NamedKey::Tab, 1)]);
        assert_eq!(d.delete_backward(), vec![Out::Key(NamedKey::Backspace, 1)]);
        assert!(d.needs_reset());
        d.reset();
        assert_eq!((d.len(), d.selection(), d.needs_reset()), (2 * SIDE, (SIDE, SIDE), false));
        // an emoji is two units: one Backspace takes both
        d.insert("😀");
        assert_eq!(d.selection(), (SIDE + 2, SIDE + 2));
        d.delete_backward();
        assert_eq!(d.selection(), (SIDE, SIDE));
        // more deletes than spaces still say Backspace
        let mut d = Doc::default();
        for _ in 0..SIDE + 3 {
            assert_eq!(d.delete_backward(), vec![Out::Key(NamedKey::Backspace, 1)]);
        }
    }

    #[test]
    fn a_composition_is_preedited_then_committed() {
        let mut d = Doc::default();
        assert_eq!(d.set_marked("に", 1, 0), vec![Out::Preedit("に".into(), Some((3, 3)))]);
        assert!(d.composing());
        assert_eq!(d.set_marked("にほ", 2, 0), vec![Out::Preedit("にほ".into(), Some((6, 6)))]);
        assert_eq!(d.marked(), Some((SIDE, SIDE + 2)));
        // no reset while composing: the system reads its own text back
        assert!(!d.needs_reset());
        assert_eq!(d.text_in(SIDE, SIDE + 2), "にほ");
        // a candidate chosen takes the composition's place
        assert_eq!(d.insert("日本"), vec![Out::Commit("日本".into())]);
        assert!(!d.composing());
        assert!(d.needs_reset());
        // kept as typed
        let mut d = Doc::default();
        d.set_marked("한", 1, 0);
        assert_eq!(d.unmark(), vec![Out::Commit("한".into())]);
        assert_eq!(d.unmark(), vec![]);
        // cancelled: an empty composition
        let mut d = Doc::default();
        d.set_marked("か", 1, 0);
        assert_eq!(d.set_marked("", 0, 0), vec![Out::Preedit(String::new(), None)]);
        assert!(!d.composing());
        // deleting inside a composition shortens it
        let mut d = Doc::default();
        d.set_marked("かな", 2, 0);
        assert_eq!(d.delete_backward(), vec![Out::Preedit("か".into(), Some((3, 3)))]);
        // Return while composing keeps the composition, then is Return
        let mut d = Doc::default();
        d.set_marked("ni", 2, 0);
        assert_eq!(d.insert("\n"), vec![Out::Commit("ni".into()), Out::Key(NamedKey::Enter, 1)]);
    }

    #[test]
    fn a_replaced_range_is_deleted_around_the_caret_then_typed() {
        let mut d = Doc::default();
        d.insert("helo");
        let caret = d.selection().1;
        assert_eq!(
            d.replace(caret - 4, caret, "hello"),
            vec![Out::Key(NamedKey::Backspace, 4), Out::Text("hello".into())]
        );
        let caret = d.selection().1;
        assert_eq!(
            d.replace(caret - 1, caret + 2, ""),
            vec![Out::Key(NamedKey::Backspace, 1), Out::Key(NamedKey::Delete, 2)]
        );
    }

    #[test]
    fn the_caret_moved_by_the_system_is_arrows() {
        let mut d = Doc::default();
        assert_eq!(d.select(SIDE - 3, SIDE - 3), vec![Out::Key(NamedKey::ArrowLeft, 3)]);
        assert_eq!(d.select(SIDE + 2, SIDE + 2), vec![Out::Key(NamedKey::ArrowRight, 5)]);
        assert_eq!(d.select(SIDE + 2, SIDE + 2), vec![]);
        // a selection is only remembered
        assert_eq!(d.select(SIDE, SIDE + 4), vec![]);
        assert_eq!(d.selection(), (SIDE, SIDE + 4));
        // inside a composition, the system's own business
        let mut d = Doc::default();
        d.set_marked("にほん", 3, 0);
        assert_eq!(d.select(SIDE + 1, SIDE + 1), vec![]);
    }

    #[test]
    fn the_space_bars_trackpad_moves_by_characters_and_lines() {
        let mut f = Float::default();
        assert!(!f.active());
        assert_eq!(f.update(10.0, 10.0), (0, 0));
        f.begin(100.0, 100.0);
        assert!(f.active());
        assert_eq!(f.update(100.0 + Float::STEP.0 * 2.5, 100.0), (2, 0));
        // the half step left over counts towards the next
        assert_eq!(f.update(100.0 + Float::STEP.0 * 3.0, 100.0), (1, 0));
        assert_eq!(f.update(100.0, 100.0 - Float::STEP.1), (-3, -1));
        f.end();
        assert!(!f.active());
        assert_eq!(
            float_keys(-2, 1),
            vec![Out::Key(NamedKey::ArrowLeft, 2), Out::Key(NamedKey::ArrowDown, 1)]
        );
        assert_eq!(float_keys(0, 0), vec![]);
    }

    #[test]
    fn a_tablets_return_and_tab_are_keys_and_letters_stay_text() {
        assert_eq!(typed_key("\n"), Some(NamedKey::Enter));
        assert_eq!(typed_key("\r"), Some(NamedKey::Enter));
        assert_eq!(typed_key("\t"), Some(NamedKey::Tab));
        for text in ["a", " ", "é", "\n\n", ""] {
            assert_eq!(typed_key(text), None, "{text:?}");
        }
    }

    #[test]
    fn utf16_ranges_become_byte_ranges() {
        let text = "にほんご";
        assert_eq!(utf16_bytes(text, 0, 2), Some((0, 6)));
        assert_eq!(utf16_bytes(text, 4, 0), Some((12, 12)));
        // an emoji is two UTF-16 units: a range inside it is no range
        let emoji = "a😀b";
        assert_eq!(utf16_bytes(emoji, 1, 2), Some((1, 5)));
        assert_eq!(utf16_bytes(emoji, 2, 1), None);
        assert_eq!(utf16_bytes(emoji, 9, 0), None);
    }
}
