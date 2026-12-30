//! iPadOS's keyboards, read by the viewer itself. winit 0.30's view only
//! takes the text the keyboard inserts (`UIKeyInput`): no composition
//! (Japanese, Chinese, Korean), no dictation's corrections, typing options
//! left to the system (capitals at the start of a line, smart quotes, no
//! secure entry for a password), and none of a hardware keyboard's keys
//! that type nothing (arrows, Escape, the function keys, Command and
//! Control shortcuts) nor any key while no field has the focus (walking).
//!
//! Two views of our own sit on winit's, drawing nothing and letting the
//! touches through, and one of them is always the first responder:
//! - the key view, while no field of the interface has the focus: every
//!   key of a hardware keyboard comes to the viewer, and no on-screen
//!   keyboard shows;
//! - the text view, while a field has it: a full `UITextInput` over a
//!   document of its own (touch/keys.rs `Doc`), so the system composes,
//!   dictates and moves the caret with the space bar as in any app, and the
//!   viewer receives what it means: text, keys, a composition. The keys
//!   that type are left to the system, the others come to the viewer.
//!
//! Both hand winit's own events (`WindowEvent::KeyboardInput`,
//! `ModifiersChanged`, `Ime`) to the app's queue, read between two runs of
//! the event loop (`drain`), so that the rest of the viewer reads them as
//! on a computer.

use crate::touch::keys::{self, Doc, Float, HidKey, Out, Repeat, Route};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSArray, NSAttributedStringKey, NSComparisonResult, NSDictionary, NSInteger, NSObjectProtocol, NSRange, NSSet, NSString,
};
use objc2_ui_kit::{
    NSWritingDirection, UIKeyInput, UIKeyboardAppearance, UIKeyboardType, UIPasteboard, UIPress, UIPressesEvent, UIResponder,
    UIReturnKeyType, UITextAutocapitalizationType, UITextAutocorrectionType, UITextInlinePredictionType, UITextInput, UITextInputDelegate,
    UITextInputStringTokenizer, UITextInputTokenizer, UITextInputTraits, UITextLayoutDirection, UITextPosition, UITextRange,
    UITextSelectionRect, UITextSmartDashesType, UITextSmartInsertDeleteType, UITextSmartQuotesType, UITextSpellCheckingType,
    UITextStorageDirection, UIView, UIViewAutoresizing, UIWritingToolsBehavior,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::MaybeUninit;
use std::time::Instant;
use winit::event::{DeviceId, ElementState, Ime, KeyEvent, Modifiers, WindowEvent};
use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, NativeKeyCode, PhysicalKey, SmolStr};

/// What the keyboards send the viewer, in their order.
pub enum Input {
    /// As winit would have sent it.
    Window(WindowEvent),
    /// The system's pasteboard, pasted with Command+V or the keyboard's
    /// Paste: the system hands it over without asking the user.
    Paste(String),
    /// The user put the on-screen keyboard away: the field lets go of the
    /// focus, as in any app, and a tap on it brings the keyboard back.
    Dismissed,
}

/// The focused field of the interface, as the text view needs it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub password: bool,
    /// The caret, in the window's points: where the system shows its
    /// candidates and its input mode.
    pub caret: [f64; 4],
    /// egui asks for the composition to end (a click elsewhere in the field).
    pub interrupt: bool,
}

#[derive(Default)]
struct State {
    doc: Doc,
    float: Float,
    /// A field has the focus: the text view is (or is being made) the
    /// first responder.
    editing: bool,
    secure: bool,
    caret: [f64; 4],
    /// What goes to the viewer, in order; `true` for the keys the text
    /// view's document gives (its Return, delete, caret moves).
    queue: Vec<(Input, bool)>,
    /// A key of a hardware keyboard came to the viewer as itself since the
    /// last `drain`: the text view's keys of the same batch are the
    /// system's own handling of it, whichever came first, and are dropped.
    hard: bool,
    /// The first responder is still to take (the window not yet able to).
    want_keys: bool,
    /// The text view had the keyboard since the field took the focus.
    had_keyboard: bool,
    mods: ModifiersState,
    /// The keys down, and where their press went: their release goes there
    /// too, whatever changed in between.
    routes: HashMap<isize, Route>,
    /// The keys down whose press came to the viewer as a key: while one is
    /// down, the system's own handling of it in the text view (its Return,
    /// its delete, its caret moved by an arrow, its repeats) is dropped.
    held: Vec<isize>,
    repeat: Repeat,
    /// The press a held key repeats.
    last: Option<(isize, KeyEvent)>,
    delegate: Option<Retained<ProtocolObject<dyn UITextInputDelegate>>>,
    tokenizer: Option<Retained<ProtocolObject<dyn UITextInputTokenizer>>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static VIEWS: RefCell<Option<(Retained<TextView>, Retained<KeyView>)>> = const { RefCell::new(None) };
    static EPOCH: Instant = Instant::now();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn now() -> f64 {
    EPOCH.with(|e| e.elapsed().as_secs_f64())
}

fn views() -> Option<(Retained<TextView>, Retained<KeyView>)> {
    VIEWS.with(|v| v.borrow().clone())
}

/// A key event as winit builds it. winit 0.30 has no constructor for
/// `KeyEvent`: its fields are public but one, `platform_specific`, which
/// on iOS is an empty struct (winit 0.30.13,
/// src/platform_impl/ios/mod.rs: `pub struct KeyEventExtra {}`).
fn key_event(
    physical_key: PhysicalKey,
    logical_key: Key,
    text: Option<SmolStr>,
    location: KeyLocation,
    state: ElementState,
    repeat: bool,
) -> KeyEvent {
    // The public fields alone: a field winit would add would make
    // `KeyEvent` larger than them and stop the build here.
    #[allow(dead_code)]
    struct Public(PhysicalKey, Key, Option<SmolStr>, KeyLocation, ElementState, bool);
    const _: () = assert!(size_of::<KeyEvent>() == size_of::<Public>());
    let mut event = MaybeUninit::<KeyEvent>::uninit();
    let p = event.as_mut_ptr();
    // SAFETY: every public field is written through a raw pointer to it,
    // never read before; the only other field is a zero-sized struct, which
    // holds no bytes and needs no initialisation (see above).
    unsafe {
        (&raw mut (*p).physical_key).write(physical_key);
        (&raw mut (*p).logical_key).write(logical_key);
        (&raw mut (*p).text).write(text);
        (&raw mut (*p).location).write(location);
        (&raw mut (*p).state).write(state);
        (&raw mut (*p).repeat).write(repeat);
        event.assume_init()
    }
}

fn keyboard_input(event: KeyEvent) -> Input {
    Input::Window(WindowEvent::KeyboardInput {
        device_id: DeviceId::dummy(),
        event,
        is_synthetic: false,
    })
}

/// The HID usage of a key the text view's document gives as a key.
fn usage_of(named: NamedKey) -> Option<isize> {
    Some(match named {
        NamedKey::Enter => 0x28,
        NamedKey::Backspace => 0x2A,
        NamedKey::Tab => 0x2B,
        NamedKey::Delete => 0x4C,
        NamedKey::ArrowRight => 0x4F,
        NamedKey::ArrowLeft => 0x50,
        NamedKey::ArrowDown => 0x51,
        NamedKey::ArrowUp => 0x52,
        _ => return None,
    })
}

impl State {
    fn push(&mut self, input: Input) {
        self.queue.push((input, false));
    }

    /// What the text view's document changes mean, as winit's events.
    fn send(&mut self, outs: Vec<Out>) {
        for out in outs {
            match out {
                Out::Key(named, times) => {
                    let Some(hid) = usage_of(named).and_then(keys::hid_key) else {
                        continue;
                    };
                    for _ in 0..times {
                        self.tap(hid);
                    }
                }
                Out::Text(text) => {
                    let text = SmolStr::new(text);
                    let physical = PhysicalKey::Unidentified(NativeKeyCode::Unidentified);
                    let logical = Key::Character(text.clone());
                    let (down, up) = (ElementState::Pressed, ElementState::Released);
                    self.push(keyboard_input(key_event(
                        physical,
                        logical.clone(),
                        Some(text),
                        KeyLocation::Standard,
                        down,
                        false,
                    )));
                    self.push(keyboard_input(key_event(physical, logical, None, KeyLocation::Standard, up, false)));
                }
                Out::Preedit(text, range) => self.push(Input::Window(WindowEvent::Ime(Ime::Preedit(text, range)))),
                Out::Commit(text) => self.push(Input::Window(WindowEvent::Ime(Ime::Commit(text)))),
            }
        }
    }

    fn tap(&mut self, hid: HidKey) {
        let (logical, text) = keys::logical(hid, "", "", self.mods);
        let physical = PhysicalKey::Code(hid.code);
        let down = key_event(physical, logical.clone(), text, hid.location, ElementState::Pressed, false);
        self.queue.push((keyboard_input(down), true));
        let up = key_event(physical, logical, None, hid.location, ElementState::Released, false);
        self.queue.push((keyboard_input(up), true));
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        if mods != self.mods {
            self.mods = mods;
            self.push(Input::Window(WindowEvent::ModifiersChanged(Modifiers::from(mods))));
        }
    }

    /// A key of a hardware keyboard went down or up: whether UIKit's own
    /// handling (the text input's) gets it too.
    fn press(&mut self, usage: isize, hid: HidKey, chars: &str, bare: &str, flags: isize, down: bool) -> bool {
        let mut mods = keys::modifiers(flags);
        // the modifier's own flag, which UIKit may give or not with its press
        if let Some(own) = hid.named.and_then(modifier_of) {
            mods.set(own, down);
        }
        let route = if down {
            let route = keys::route(self.editing, self.doc.composing(), hid, mods);
            self.routes.insert(usage, route);
            route
        } else {
            self.routes
                .remove(&usage)
                .unwrap_or_else(|| keys::route(self.editing, self.doc.composing(), hid, mods))
        };
        if route == Route::System {
            if !down {
                self.set_mods(mods);
            }
            return true;
        }
        let (logical, text) = keys::logical(hid, chars, bare, mods);
        let physical = PhysicalKey::Code(hid.code);
        if down {
            self.set_mods(mods);
            let event = key_event(physical, logical, text, hid.location, ElementState::Pressed, false);
            self.push(keyboard_input(event.clone()));
            if route == Route::Keys && !hid.is_modifier() {
                self.held.push(usage);
                self.hard = true;
            }
            let repeats = !hid.is_modifier() && hid.code != KeyCode::CapsLock;
            self.repeat.press(usage, now(), repeats);
            self.last = repeats.then_some((usage, event));
        } else {
            let event = key_event(physical, logical, None, hid.location, ElementState::Released, false);
            self.push(keyboard_input(event));
            self.held.retain(|&u| u != usage);
            self.repeat.release(usage);
            self.set_mods(mods);
        }
        route == Route::Both
    }
}

fn modifier_of(named: NamedKey) -> Option<ModifiersState> {
    Some(match named {
        NamedKey::Shift => ModifiersState::SHIFT,
        NamedKey::Control => ModifiersState::CONTROL,
        NamedKey::Alt => ModifiersState::ALT,
        NamedKey::Super => ModifiersState::SUPER,
        _ => return None,
    })
}

/// The presses of a set UIKit gives a view, read; the ones UIKit's own
/// handling gets too are given back, to pass to `super`.
fn presses(presses: &NSSet<UIPress>, mtm: MainThreadMarker, down: bool) -> Vec<Retained<UIPress>> {
    let mut forward = Vec::new();
    for press in presses.to_vec() {
        let key = press.key(mtm);
        let read = key.as_ref().and_then(|key| {
            let usage = key.keyCode().0;
            let hid = keys::hid_key(usage)?;
            let chars = key.characters().to_string();
            let bare = key.charactersIgnoringModifiers().to_string();
            Some(with(|s| s.press(usage, hid, &chars, &bare, key.modifierFlags().bits(), down)))
        });
        // (a press with no key, or a key the viewer does not know: the system's)
        if read.unwrap_or(true) {
            forward.push(press);
        }
    }
    forward
}

define_class!(
    // SAFETY: UIView has no subclassing requirements; no Drop.
    #[unsafe(super(UIView, UIResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    struct KeyView;

    impl KeyView {
        #[unsafe(method(pressesBegan:withEvent:))]
        fn presses_began(&self, set: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            let forward = presses(set, self.mtm(), true);
            if !forward.is_empty() {
                let set = NSSet::from_retained_slice(&forward);
                // SAFETY: UIResponder's own method, with its own arguments.
                let _: () = unsafe { msg_send![super(self), pressesBegan: &*set, withEvent: event] };
            }
        }

        #[unsafe(method(pressesEnded:withEvent:))]
        fn presses_ended(&self, set: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            let forward = presses(set, self.mtm(), false);
            if !forward.is_empty() {
                let set = NSSet::from_retained_slice(&forward);
                // SAFETY: as above.
                let _: () = unsafe { msg_send![super(self), pressesEnded: &*set, withEvent: event] };
            }
        }

        #[unsafe(method(pressesCancelled:withEvent:))]
        fn presses_cancelled(&self, set: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            let forward = presses(set, self.mtm(), false);
            if !forward.is_empty() {
                let set = NSSet::from_retained_slice(&forward);
                // SAFETY: as above.
                let _: () = unsafe { msg_send![super(self), pressesCancelled: &*set, withEvent: event] };
            }
        }

        #[unsafe(method(canBecomeFirstResponder))]
        fn can_become_first_responder(&self) -> bool {
            true
        }
    }
);

define_class!(
    // SAFETY: UITextPosition is meant to be subclassed; no Drop.
    #[unsafe(super(UITextPosition, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = usize]
    struct Position;
);

impl Position {
    fn at(mtm: MainThreadMarker, offset: usize) -> Retained<UITextPosition> {
        let this = Self::alloc(mtm).set_ivars(offset);
        // SAFETY: NSObject's init.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.into_super()
    }
}

define_class!(
    // SAFETY: UITextRange is meant to be subclassed, overriding these three;
    // no Drop.
    #[unsafe(super(UITextRange, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = (usize, usize)]
    struct Range;

    impl Range {
        #[unsafe(method_id(start))]
        fn start(&self) -> Retained<UITextPosition> {
            Position::at(self.mtm(), self.ivars().0)
        }

        #[unsafe(method_id(end))]
        fn end(&self) -> Retained<UITextPosition> {
            Position::at(self.mtm(), self.ivars().1)
        }

        #[unsafe(method(isEmpty))]
        fn is_empty(&self) -> bool {
            self.ivars().0 >= self.ivars().1
        }
    }
);

impl Range {
    fn span(mtm: MainThreadMarker, start: usize, end: usize) -> Retained<UITextRange> {
        let this = Self::alloc(mtm).set_ivars((start.min(end), end.max(start)));
        // SAFETY: NSObject's init.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.into_super()
    }
}

/// The offset a position of ours holds; a position of someone else's (none
/// is expected) reads as the document's start.
fn offset(position: &UITextPosition) -> usize {
    position.downcast_ref::<Position>().map_or(0, |p| *p.ivars())
}

fn bounds(range: &UITextRange) -> (usize, usize) {
    range.downcast_ref::<Range>().map_or((0, 0), |r| *r.ivars())
}

fn rect(caret: [f64; 4]) -> CGRect {
    CGRect::new(CGPoint::new(caret[0], caret[1]), CGSize::new(caret[2].max(1.0), caret[3].max(1.0)))
}

define_class!(
    // SAFETY: KeyView has no subclassing requirements; no Drop. The keys
    // are read as in the key view; the text input methods are UITextInput's,
    // whose document is `State::doc`.
    #[unsafe(super(KeyView, UIView, UIResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    struct TextView;

    impl TextView {
        #[unsafe(method(paste:))]
        fn paste(&self, _sender: Option<&AnyObject>) {
            // SAFETY: a plain property read on the main thread; the system
            // called this for the user's Paste, so it asks nothing.
            if let Some(text) = unsafe { UIPasteboard::generalPasteboard().string() } {
                with(|s| s.push(Input::Paste(text.to_string())));
            }
        }

        #[unsafe(method(canPerformAction:withSender:))]
        fn can_perform(&self, action: Sel, _sender: Option<&AnyObject>) -> bool {
            // Paste only: copy, cut and select all are the interface's own
            // shortcuts, which then come as keys
            // SAFETY: a plain property read on the main thread.
            action == sel!(paste:) && unsafe { UIPasteboard::generalPasteboard().hasStrings() }
        }

        #[unsafe(method(beginFloatingCursorAtPoint:))]
        fn begin_floating(&self, point: CGPoint) {
            with(|s| s.float.begin(point.x, point.y));
        }

        #[unsafe(method(updateFloatingCursorAtPoint:))]
        fn update_floating(&self, point: CGPoint) {
            with(|s| {
                let (across, down) = s.float.update(point.x, point.y);
                s.send(keys::float_keys(across, down));
            });
        }

        #[unsafe(method(endFloatingCursor))]
        fn end_floating(&self) {
            with(|s| s.float.end());
        }
    }

    unsafe impl NSObjectProtocol for TextView {}

    unsafe impl UITextInputTraits for TextView {
        #[unsafe(method(autocapitalizationType))]
        fn autocapitalization(&self) -> UITextAutocapitalizationType {
            UITextAutocapitalizationType::None
        }

        #[unsafe(method(autocorrectionType))]
        fn autocorrection(&self) -> UITextAutocorrectionType {
            UITextAutocorrectionType::No
        }

        #[unsafe(method(spellCheckingType))]
        fn spell_checking(&self) -> UITextSpellCheckingType {
            UITextSpellCheckingType::No
        }

        #[unsafe(method(smartQuotesType))]
        fn smart_quotes(&self) -> UITextSmartQuotesType {
            UITextSmartQuotesType::No
        }

        #[unsafe(method(smartDashesType))]
        fn smart_dashes(&self) -> UITextSmartDashesType {
            UITextSmartDashesType::No
        }

        #[unsafe(method(smartInsertDeleteType))]
        fn smart_insert_delete(&self) -> UITextSmartInsertDeleteType {
            UITextSmartInsertDeleteType::No
        }

        #[unsafe(method(inlinePredictionType))]
        fn inline_prediction(&self) -> UITextInlinePredictionType {
            UITextInlinePredictionType::No
        }

        #[unsafe(method(writingToolsBehavior))]
        fn writing_tools(&self) -> UIWritingToolsBehavior {
            UIWritingToolsBehavior::None
        }

        #[unsafe(method(keyboardType))]
        fn keyboard_type(&self) -> UIKeyboardType {
            UIKeyboardType::Default
        }

        #[unsafe(method(keyboardAppearance))]
        fn keyboard_appearance(&self) -> UIKeyboardAppearance {
            UIKeyboardAppearance::Dark
        }

        #[unsafe(method(returnKeyType))]
        fn return_key(&self) -> UIReturnKeyType {
            UIReturnKeyType::Default
        }

        #[unsafe(method(isSecureTextEntry))]
        fn secure(&self) -> bool {
            with(|s| s.secure)
        }
    }

    unsafe impl UIKeyInput for TextView {
        #[unsafe(method(hasText))]
        fn has_text(&self) -> bool {
            true
        }

        #[unsafe(method(insertText:))]
        fn insert_text(&self, text: &NSString) {
            let text = text.to_string();
            with(|s| {
                let outs = s.doc.insert(&text);
                s.send(outs);
            });
        }

        #[unsafe(method(deleteBackward))]
        fn delete_backward(&self) {
            with(|s| {
                let outs = s.doc.delete_backward();
                s.send(outs);
            });
        }
    }

    unsafe impl UITextInput for TextView {
        #[unsafe(method_id(textInRange:))]
        fn text_in_range(&self, range: &UITextRange) -> Option<Retained<NSString>> {
            let (start, end) = bounds(range);
            Some(NSString::from_str(&with(|s| s.doc.text_in(start, end))))
        }

        #[unsafe(method(replaceRange:withText:))]
        fn replace_range(&self, range: &UITextRange, text: &NSString) {
            let (start, end) = bounds(range);
            let text = text.to_string();
            with(|s| {
                let outs = s.doc.replace(start, end, &text);
                s.send(outs);
            });
        }

        #[unsafe(method_id(selectedTextRange))]
        fn selected_text_range(&self) -> Option<Retained<UITextRange>> {
            let (start, end) = with(|s| s.doc.selection());
            Some(Range::span(self.mtm(), start, end))
        }

        #[unsafe(method(setSelectedTextRange:))]
        fn set_selected_text_range(&self, range: Option<&UITextRange>) {
            let Some((start, end)) = range.map(bounds) else {
                return;
            };
            with(|s| {
                let outs = s.doc.select(start, end);
                // (the space bar's trackpad moves the caret itself, above)
                if !s.float.active() {
                    s.send(outs);
                }
            });
        }

        #[unsafe(method_id(markedTextRange))]
        fn marked_text_range(&self) -> Option<Retained<UITextRange>> {
            with(|s| s.doc.marked()).map(|(start, end)| Range::span(self.mtm(), start, end))
        }

        #[unsafe(method_id(markedTextStyle))]
        fn marked_text_style(&self) -> Option<Retained<NSDictionary<NSAttributedStringKey, AnyObject>>> {
            None
        }

        #[unsafe(method(setMarkedTextStyle:))]
        fn set_marked_text_style(&self, _style: Option<&NSDictionary<NSAttributedStringKey, AnyObject>>) {}

        #[unsafe(method(setMarkedText:selectedRange:))]
        fn set_marked_text(&self, text: Option<&NSString>, selected: NSRange) {
            let text = text.map(|t| t.to_string()).unwrap_or_default();
            with(|s| {
                let outs = s.doc.set_marked(&text, selected.location, selected.length);
                s.send(outs);
            });
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            with(|s| {
                let outs = s.doc.unmark();
                s.send(outs);
            });
        }

        #[unsafe(method_id(beginningOfDocument))]
        fn beginning_of_document(&self) -> Retained<UITextPosition> {
            Position::at(self.mtm(), 0)
        }

        #[unsafe(method_id(endOfDocument))]
        fn end_of_document(&self) -> Retained<UITextPosition> {
            Position::at(self.mtm(), with(|s| s.doc.len()))
        }

        #[unsafe(method_id(textRangeFromPosition:toPosition:))]
        fn range_from(&self, from: &UITextPosition, to: &UITextPosition) -> Option<Retained<UITextRange>> {
            Some(Range::span(self.mtm(), offset(from), offset(to)))
        }

        #[unsafe(method_id(positionFromPosition:offset:))]
        fn position_offset(&self, position: &UITextPosition, by: NSInteger) -> Option<Retained<UITextPosition>> {
            step(self.mtm(), position, by)
        }

        #[unsafe(method_id(positionFromPosition:inDirection:offset:))]
        fn position_direction(
            &self,
            position: &UITextPosition,
            direction: UITextLayoutDirection,
            by: NSInteger,
        ) -> Option<Retained<UITextPosition>> {
            // one line: no line above or below
            let by = match direction {
                UITextLayoutDirection::Right => Some(by),
                UITextLayoutDirection::Left => by.checked_neg(),
                _ => None,
            };
            by.and_then(|by| step(self.mtm(), position, by))
        }

        #[unsafe(method(comparePosition:toPosition:))]
        fn compare(&self, a: &UITextPosition, b: &UITextPosition) -> NSComparisonResult {
            match offset(a).cmp(&offset(b)) {
                std::cmp::Ordering::Less => NSComparisonResult::Ascending,
                std::cmp::Ordering::Equal => NSComparisonResult::Same,
                std::cmp::Ordering::Greater => NSComparisonResult::Descending,
            }
        }

        #[unsafe(method(offsetFromPosition:toPosition:))]
        fn offset_between(&self, from: &UITextPosition, to: &UITextPosition) -> NSInteger {
            offset(to) as NSInteger - offset(from) as NSInteger
        }

        #[unsafe(method_id(inputDelegate))]
        fn input_delegate(&self) -> Option<Retained<ProtocolObject<dyn UITextInputDelegate>>> {
            with(|s| s.delegate.clone())
        }

        #[unsafe(method(setInputDelegate:))]
        fn set_input_delegate(&self, delegate: Option<&ProtocolObject<dyn UITextInputDelegate>>) {
            let delegate = delegate.map(|d| d.retain());
            with(|s| s.delegate = delegate);
        }

        #[unsafe(method_id(tokenizer))]
        fn tokenizer(&self) -> Retained<ProtocolObject<dyn UITextInputTokenizer>> {
            with(|s| s.tokenizer.clone()).unwrap_or_else(|| {
                let responder: &UIResponder = self;
                // SAFETY: `self` implements UITextInput, as the initialiser asks.
                let tokenizer = unsafe {
                    UITextInputStringTokenizer::initWithTextInput(UITextInputStringTokenizer::alloc(self.mtm()), responder)
                };
                let tokenizer = ProtocolObject::from_retained(tokenizer);
                with(|s| s.tokenizer = Some(tokenizer.clone()));
                tokenizer
            })
        }

        #[unsafe(method_id(positionWithinRange:farthestInDirection:))]
        fn farthest(&self, range: &UITextRange, direction: UITextLayoutDirection) -> Option<Retained<UITextPosition>> {
            let (start, end) = bounds(range);
            let at = match direction {
                UITextLayoutDirection::Left | UITextLayoutDirection::Up => start,
                _ => end,
            };
            Some(Position::at(self.mtm(), at))
        }

        #[unsafe(method_id(characterRangeByExtendingPosition:inDirection:))]
        fn extend(&self, position: &UITextPosition, direction: UITextLayoutDirection) -> Option<Retained<UITextRange>> {
            let at = offset(position);
            let len = with(|s| s.doc.len());
            let (start, end) = match direction {
                UITextLayoutDirection::Left | UITextLayoutDirection::Up => (at.saturating_sub(1), at),
                _ => (at, (at + 1).min(len)),
            };
            Some(Range::span(self.mtm(), start, end))
        }

        #[unsafe(method(baseWritingDirectionForPosition:inDirection:))]
        fn writing_direction(&self, _position: &UITextPosition, _direction: UITextStorageDirection) -> NSWritingDirection {
            NSWritingDirection::Natural
        }

        #[unsafe(method(setBaseWritingDirection:forRange:))]
        fn set_writing_direction(&self, _direction: NSWritingDirection, _range: &UITextRange) {}

        #[unsafe(method(firstRectForRange:))]
        fn first_rect(&self, _range: &UITextRange) -> CGRect {
            rect(with(|s| s.caret))
        }

        #[unsafe(method(caretRectForPosition:))]
        fn caret_rect(&self, _position: &UITextPosition) -> CGRect {
            rect(with(|s| s.caret))
        }

        #[unsafe(method_id(selectionRectsForRange:))]
        fn selection_rects(&self, _range: &UITextRange) -> Retained<NSArray<UITextSelectionRect>> {
            NSArray::new()
        }

        #[unsafe(method_id(closestPositionToPoint:))]
        fn closest(&self, _point: CGPoint) -> Option<Retained<UITextPosition>> {
            Some(Position::at(self.mtm(), with(|s| s.doc.selection().1)))
        }

        #[unsafe(method_id(closestPositionToPoint:withinRange:))]
        fn closest_within(&self, _point: CGPoint, range: &UITextRange) -> Option<Retained<UITextPosition>> {
            Some(Position::at(self.mtm(), bounds(range).0))
        }

        #[unsafe(method_id(characterRangeAtPoint:))]
        fn range_at(&self, _point: CGPoint) -> Option<Retained<UITextRange>> {
            None
        }
    }
);

/// A position `by` units from another, inside the document.
fn step(mtm: MainThreadMarker, position: &UITextPosition, by: NSInteger) -> Option<Retained<UITextPosition>> {
    let at = offset(position).checked_add_signed(by)?;
    (at <= with(|s| s.doc.len())).then(|| Position::at(mtm, at))
}

impl KeyView {
    fn new(mtm: MainThreadMarker, frame: CGRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: UIView's designated initialiser.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

impl TextView {
    fn new(mtm: MainThreadMarker, frame: CGRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: UIView's designated initialiser.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// A view of ours over winit's, all of it, drawing nothing and letting the
/// touches through.
fn place(view: &UIView, over: &UIView) {
    view.setUserInteractionEnabled(false);
    view.setAutoresizingMask(UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight);
    over.addSubview(view);
}

/// The key and text views, on winit's view: the key view takes the keys
/// from now on. A view made again (a graphics device lost) takes them over.
pub(super) fn attach(over: &UIView) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if let Some((text, key)) = views() {
        text.removeFromSuperview();
        key.removeFromSuperview();
    }
    let text = TextView::new(mtm, over.bounds());
    let key = KeyView::new(mtm, over.bounds());
    place(&text, over);
    place(&key, over);
    VIEWS.with(|v| *v.borrow_mut() = Some((text, key)));
    with(|s| *s = State::default());
    take_keys();
}

/// The first responder for the state: the text view while a field has the
/// focus, the key view otherwise. A view not yet able to (its window not
/// yet the key window) tries again at the next `drain`.
fn take_keys() {
    let Some((text, key)) = views() else {
        return;
    };
    let editing = with(|s| {
        // a held key's release still comes, its repeat stops
        s.repeat.clear();
        s.editing
    });
    let ok = if editing {
        text.becomeFirstResponder()
    } else {
        key.becomeFirstResponder()
    };
    let tried = with(|s| std::mem::replace(&mut s.want_keys, !ok));
    if !ok && !tried {
        log::warn!(
            "iPadOS: the {} view cannot take the keyboard yet",
            if editing { "text" } else { "key" }
        );
    }
}

/// The focused field of the interface, each frame (None: no field).
pub fn follow(field: Option<Field>) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let Some((text, _)) = views() else {
        return;
    };
    let (switch, reload, interrupt) = with(|s| {
        let editing = field.is_some();
        let switch = editing != s.editing;
        s.editing = editing;
        if switch {
            s.had_keyboard = false;
        }
        let mut reload = false;
        let mut interrupt = false;
        if let Some(field) = field {
            s.caret = field.caret;
            reload = field.password != s.secure && !switch;
            s.secure = field.password;
            interrupt = field.interrupt && s.doc.composing();
        }
        (switch, reload, interrupt || (switch && s.doc.composing()))
    });
    if interrupt || switch {
        reset(&text, true);
    }
    if switch {
        take_keys();
    } else if reload {
        // a field's secure entry changed under the keyboard
        text.reloadInputViews();
    }
}

/// The text view's document back to its spaces, the system told.
fn reset(text: &TextView, force: bool) {
    let (delegate, due) = with(|s| (s.delegate.clone(), force || s.doc.needs_reset()));
    if !due {
        return;
    }
    let input = ProtocolObject::<dyn UITextInput>::from_ref(text);
    if let Some(d) = &delegate {
        d.selectionWillChange(Some(input));
        d.textWillChange(Some(input));
    }
    with(|s| {
        s.doc.reset();
        s.float.end();
    });
    if let Some(d) = &delegate {
        d.textDidChange(Some(input));
        d.selectionDidChange(Some(input));
    }
}

/// What the keyboards sent since the last call, and a held key's repeat;
/// the text view's document goes back to its spaces, between two calls of
/// the system.
pub fn drain() -> Vec<Input> {
    if MainThreadMarker::new().is_none() {
        return Vec::new();
    }
    if let Some((text, _)) = views() {
        reset(&text, false);
        if with(|s| s.want_keys) {
            take_keys();
        } else if with(|s| s.editing) {
            let has = text.isFirstResponder();
            with(|s| {
                if has {
                    s.had_keyboard = true;
                } else if std::mem::take(&mut s.had_keyboard) {
                    s.push(Input::Dismissed);
                }
            });
        }
    }
    with(|s| {
        if let Some(usage) = s.repeat.due(now())
            && let Some((held, press)) = &s.last
            && *held == usage
        {
            let mut again = press.clone();
            again.repeat = true;
            s.push(keyboard_input(again));
        }
        let drop_soft = std::mem::take(&mut s.hard) || !s.held.is_empty();
        std::mem::take(&mut s.queue)
            .into_iter()
            .filter(|(_, soft)| !(drop_soft && *soft))
            .map(|(input, _)| input)
            .collect()
    })
}

/// The app went behind another: the keys held are let go, as a computer's
/// system does when its window loses the focus.
pub fn release_all() {
    with(|s| {
        s.repeat.clear();
        s.last = None;
        s.held.clear();
        let downs: Vec<isize> = s.routes.drain().filter(|(_, r)| *r != Route::System).map(|(u, _)| u).collect();
        for usage in downs {
            if let Some(hid) = keys::hid_key(usage) {
                let (logical, _) = keys::logical(hid, "", "", ModifiersState::empty());
                let up = key_event(
                    PhysicalKey::Code(hid.code),
                    logical,
                    None,
                    hid.location,
                    ElementState::Released,
                    false,
                );
                s.push(keyboard_input(up));
            }
        }
        s.set_mods(ModifiersState::empty());
    });
}

/// The key view takes the keys again when the app comes back in front.
pub fn resume() {
    if MainThreadMarker::new().is_some() {
        take_keys();
    }
}
