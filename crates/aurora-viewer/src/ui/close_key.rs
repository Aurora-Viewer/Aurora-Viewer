// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloater.cpp, llui/llfloater.h, newview/llfloatermap.cpp,
//   newview/llfloatermap.h, llwindow/llkeyboardmacosx.cpp,
//   llwindow/llkeyboardmacosx.h, llui/llmultifloater.cpp,
//   llui/llmultifloater.h, newview/llviewerinput.cpp, newview/llviewerinput.h,
//   newview/llviewermenufile.cpp, newview/llscriptfloater.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Ctrl+W closes the frontmost window, as File › Close Window does
//! (LLFileCloseWindow, indra/newview/llviewermenufile.cpp;
//! LLFloater::closeFrontmostFloater and LLFloaterView::
//! getFrontmostClosableFloater, indra/llui/llfloater.cpp, originally LGPL
//! 2.1): the window on top, minimized or not, wherever the keyboard is.
//! Ctrl+Shift+W closes every one of them, as File › Close All Windows
//! (LLFileCloseAllWindows, LLFloaterView::closeAllChildren; menu_viewer.xml
//! `shortcut="control|shift|W"`). On macOS Command is the same keyboard
//! mask as Control.
//!
//! The menu's accelerator goes before the focused field there; egui's text
//! fields take Ctrl+W to erase a word, so the key is taken at the start of
//! the interface's frame ([`begin`]), before any field reads it, and only
//! when a window is there to close. Every `widgets::Floater` declares itself
//! while it is drawn ([`shown`]) and closes as its cross would when the key
//! is for it ([`take`]). The Conversations window asks first, to close its
//! conversation shown instead (LLMultiFloater::closeDockedFloater); Close
//! All still closes that window. The mini-map hides its title bar but is a
//! window like the others (`LLFloaterMap`, `floater_map.xml`), so Close
//! Window takes it. A window without a close cross (the small camera,
//! `Floater::without_close`) is passed over for the one behind, as
//! getFrontmostClosableFloater skips a floater that is not closeable;
//! Close All still closes it ([`shown_extra`]). Script prompts are windows of their own while they show
//! as toasts: Close Window takes the newest before the windows behind it
//! ([`shown_prompt`]); kept in the notification list, Close All still closes
//! them ([`shown_extra`]).
//!
//! What came up on its own does not take Close Window from the window in
//! use (#6032): Close Window takes the window or prompt the user opened or
//! clicked in last. A script prompt is theirs only once clicked in (its
//! own card, not the toasts beside it); a window is theirs when it appears
//! within a second of a click or a shortcut key (Ctrl, Alt or a function
//! key, never a key typed into a field), and otherwise once clicked in.
//! Only with none of those does the order above decide. A visible
//! difference from Firestorm, whose Close Window follows the z-order
//! (LLFileCloseWindow, LLFloaterView::getFrontmostClosableFloater): a
//! script dialog opens without the focus (LLScriptFloater::show,
//! indra/newview/llscriptfloater.cpp, `setAutoFocus(false)`) but still comes
//! to the front (LLFloaterView::bringToFront), so Close Window closes it
//! first, as it does any floater the grid opens. Here Close Window closes the
//! window last used, and leaves what appeared on its own until it is used
//! (feedback board post 1059). Firestorm's permission questions are toasts
//! Close Window never closes.
//!
//! A window in its window outside the viewer's (outside.rs) is the front
//! one when the keyboard is in it: the keys pressed there are its own
//! ([`pressed_outside`]) and close it, or every window, at the next frame
//! of the interface. Pressed in the viewer's window, Ctrl+W stays the
//! front window's inside. Not in the Legacy Viewer, whose floaters stay
//! inside its window.

use crate::keybinds::{Input, Mods};
use egui::{Id, Order};
use std::collections::{HashMap, HashSet};
use winit::keyboard::{Key as NativeKey, KeyCode};

/// Reserve Close Window and Close All Windows before native movement and
/// gestures, including repeats. `mods.ctrl` is the keyboard mask: Control,
/// and Command on macOS ([`crate::keybinds::control_down`]; both set
/// MASK_CONTROL in LLKeyboardMacOSX::currentMask). Shift is Close All;
/// Alt is Close Window Group and stays free. egui still receives the event
/// and decides what closes (or edits a word when nothing is open).
/// LLViewerInput::scanKey (indra/newview/llviewerinput.cpp) likewise
/// leaves menu accelerators out of held controls. Drop an earlier hold
/// too, so releasing the modifier before W cannot resume movement. The
/// viewer never passes the auto-repeat of a W held before Ctrl
/// ([`crate::keybinds::KeyBindings::held_repeat`]): walking, then Ctrl+R,
/// keeps walking.
pub fn take_native_key(key: &NativeKey, code: KeyCode, mods: Mods, down: &mut HashSet<Input>) -> bool {
    if mods.ctrl && !mods.alt && crate::keybinds::native_shortcut_key(key, code) == Some(egui::Key::W) {
        down.remove(&Input::key(code));
        true
    } else {
        false
    }
}

/// The windows drawn on the last frame, the one Ctrl+W closes this frame,
/// and whether Ctrl+Shift+W closes every window drawn then.
#[derive(Clone, Default)]
struct State {
    shown: Vec<(Id, u64)>,
    /// Surfaces outside the frontmost list, such as a script prompt. Close All only.
    extra: Vec<(Id, u64)>,
    /// Script prompts shown as windows, with their order (the notification
    /// id): Close Window takes the newest, over the windows behind it.
    prompts: Vec<(Id, u64, u64)>,
    target: Option<(Id, u64)>,
    all: bool,
    /// Pressed in a window outside the viewer's, for the next frame: that
    /// window to close, or every window (`None`), with the frame.
    outside: Option<(Option<Id>, u64)>,
    /// When the user last brought each window or prompt forward: opened
    /// it (a window that appeared just after their click or shortcut) or
    /// pressed in it. One that appeared on its own is absent until pressed
    /// in (#6032). With the time, the order of the presses within its frame
    /// (`APPEARED` for one that appeared): two clicks of one frame keep
    /// their order.
    active: HashMap<Id, (f64, u32)>,
    /// Where each script prompt's card was drawn last frame: a click there
    /// brings that prompt forward, not the others of the stack.
    prompt_rects: HashMap<Id, (egui::LayerId, egui::Rect)>,
    /// The time of the user's last click or shortcut key.
    last_input: f64,
    /// The window on top at the start of the last frame, and that time.
    top: Option<Id>,
    top_at: f64,
}

/// A window that appears this long after the user's last click or shortcut
/// opened on its own (a script, a notice, a delivery), not at their asking.
const OPENED_BY_THE_USER: f64 = 1.0;

fn state_id() -> Id {
    Id::unique("close_key_state")
}

fn typed_id() -> Id {
    Id::unique("close_key_typed")
}

/// The Ctrl+W or Ctrl+Shift+W that comes after `queued` in this frame's
/// input is a text field's (the open Command Search's query, where it deletes
/// a word): [`begin`] closes nothing for that press.
pub fn leave_press(ctx: &egui::Context, queued: &[egui::Event]) {
    let nth = queued.iter().filter(|e| is_close_press(e)).count();
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<usize>>(typed_id()).push(nth));
}

/// Control counts beside Command: on macOS a Control key becomes Command as
/// well only as the frame starts ([`crate::keybinds::adopt_mac_control_keys`]),
/// after [`leave_press`] and before [`begin`], which count the same presses.
fn is_close_press(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key { key: egui::Key::W, pressed: true, modifiers, .. } if modifiers.command || modifiers.ctrl)
}

/// [`pressed_alone`] for W, without the presses left to a text field.
fn pressed_for_windows(ctx: &egui::Context, modifiers: egui::Modifiers, left: &[usize]) -> bool {
    ctx.input(|i| {
        i.events.iter().filter(|e| is_close_press(e)).enumerate().any(|(nth, e)| {
            !left.contains(&nth) && matches!(e, egui::Event::Key { repeat: false, modifiers: m, .. } if m.matches_exact(modifiers))
        })
    })
}

/// The window `id` is drawn this frame: Ctrl+W can close it on the next,
/// and Ctrl+Shift+W closes it with the others.
pub fn shown(ctx: &egui::Context, id: Id) {
    note(ctx, id, false);
}

/// A surface drawn this frame that Ctrl+W does not pick as frontmost.
/// Ctrl+Shift+W still closes it (a script prompt kept in the list).
pub fn shown_extra(ctx: &egui::Context, id: Id) {
    note(ctx, id, true);
}

/// A script prompt shown as a window this frame: Ctrl+W closes the newest
/// visible one, over the windows behind it, and Ctrl+Shift+W all of them.
/// `order` tells the newest (the notification id).
/// A prompt is never the user's for appearing, even just after their
/// press: scripts send them at any time (#6032).
pub fn shown_prompt(ctx: &egui::Context, id: Id, order: u64) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<State>(state_id());
        let new = !listed_prompt(&state.prompts, id, frame);
        state.prompts.retain(|(other, at, _)| *other != id && at + 1 >= frame);
        state.prompts.push((id, frame, order));
        if new {
            state.active.remove(&id);
        }
    });
}

/// Where the card of the script prompt `id` was drawn, on `layer`: a click
/// in it brings that prompt forward for Close Window.
pub fn prompt_rect(ctx: &egui::Context, id: Id, layer: egui::LayerId, rect: egui::Rect) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<State>(state_id())
            .prompt_rects
            .insert(id, (layer, rect));
    });
}

fn note(ctx: &egui::Context, id: Id, extra: bool) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<State>(state_id());
        let list = if extra { &mut state.extra } else { &mut state.shown };
        let new = !listed(list, id, frame);
        list.retain(|(other, at)| *other != id && at + 1 >= frame);
        list.push((id, frame));
        if new && !extra {
            state.appeared(id, now);
        }
    });
}

impl State {
    /// `id` shows from this frame on: brought forward by the user when it
    /// follows their press closely, on its own otherwise.
    fn appeared(&mut self, id: Id, now: f64) {
        if self.last_input > 0.0 && now - self.last_input <= OPENED_BY_THE_USER {
            self.active.insert(id, (now, APPEARED));
        } else {
            self.active.remove(&id);
        }
    }

    /// A window already shown came on top of one still there (`windows`
    /// back to front) just after the user's click or shortcut: theirs, as
    /// one they opened. A shortcut that brings an open window forward
    /// (Ctrl+H raises Conversations) does it, with no click in it. One
    /// raised on its own, long after their press (the grid), is not; nor the
    /// one left on top when the window over it closes.
    fn raised(&mut self, windows: &[Id], now: f64) {
        let top = windows.last().copied();
        if let (Some(top), Some(was)) = (top, self.top)
            && top != was
            && windows.contains(&was)
            && self.last_input > 0.0
            && now - self.last_input <= OPENED_BY_THE_USER
            // a press in it raised it: that press already counts, and a
            // press elsewhere since stays newer
            && self.active.get(&top).is_none_or(|(at, _)| *at < self.top_at)
        {
            // dated from the frame that raised it, so a press of a later
            // frame (on a prompt) stays the newer one
            self.active.insert(top, (self.top_at, APPEARED));
        }
        self.top = top;
        self.top_at = now;
    }

    /// The window or prompt the user brought forward last, of those shown:
    /// the newest prompt, else the highest window, among those of the same
    /// moment. `windows` are back to front.
    fn last_active(&self, windows: &[Id]) -> Option<Id> {
        let windows = windows.iter().enumerate().map(|(i, id)| (*id, (0_u8, i as u64)));
        let prompts = self.prompts.iter().map(|(id, _, order)| (*id, (1_u8, *order)));
        windows
            .chain(prompts)
            .filter_map(|(id, rank)| self.active.get(&id).map(|at| (id, *at, rank)))
            .max_by(|a, b| a.1.0.total_cmp(&b.1.0).then(a.1.1.cmp(&b.1.1)).then(a.2.cmp(&b.2)))
            .map(|(id, _, _)| id)
    }
}

/// The order of a window or prompt that appeared after the user's press:
/// above the presses of its frame, which brought it.
const APPEARED: u32 = u32::MAX;

fn listed(list: &[(Id, u64)], id: Id, frame: u64) -> bool {
    list.iter().any(|(other, at)| *other == id && at + 1 >= frame)
}

fn listed_prompt(list: &[(Id, u64, u64)], id: Id, frame: u64) -> bool {
    list.iter().any(|(other, at, _)| *other == id && at + 1 >= frame)
}

/// At the start of the interface's frame: Ctrl+Shift+W closes every window
/// drawn on the last frame, and Ctrl+W alone goes to the frontmost. The key
/// is taken. Nothing with a dialog open (the menu entry is disabled while
/// an alert shows), nor without a window: a field keeps the key then.
pub fn begin(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let mut state = ctx.data(|d| d.get_temp::<State>(state_id())).unwrap_or_default();
    state.shown.retain(|(_, at)| at + 1 >= frame);
    state.extra.retain(|(_, at)| at + 1 >= frame);
    state.prompts.retain(|(_, at, _)| at + 1 >= frame);
    state.target = None;
    state.all = false;
    let State {
        shown,
        prompts,
        active,
        prompt_rects,
        ..
    } = &mut state;
    active.retain(|id, _| shown.iter().any(|(other, _)| other == id) || prompts.iter().any(|(other, _, _)| other == id));
    prompt_rects.retain(|id, _| prompts.iter().any(|(other, _, _)| other == id));
    note_presses(ctx, &mut state);
    let left = ctx.data_mut(|d| d.remove_temp::<Vec<usize>>(typed_id())).unwrap_or_default();
    // back to front: a window's own layer, Middle, or Foreground over the
    // photo viewfinder (the poser)
    let windows: Vec<Id> = ctx.memory(|m| {
        m.layer_ids()
            .filter_map(|layer| {
                state
                    .shown
                    .iter()
                    .find(|(id, _)| layer.id == *id && layer.order != Order::Background)
            })
            .map(|(id, _)| *id)
            .collect()
    });
    state.raised(&windows, ctx.input(|i| i.time));
    let outside = state.outside.take().filter(|(_, at)| at + 1 >= frame);
    // held down, it closes once, not on each repeat
    if ctx.memory(|m| m.top_modal_layer()).is_none() {
        let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        let any = !state.shown.is_empty() || !state.extra.is_empty() || !state.prompts.is_empty();
        if let Some((asked, _)) = outside {
            match asked {
                Some(id) => state.target = Some((id, frame)),
                None => state.all = any,
            }
        } else if pressed_for_windows(ctx, shift, &left) && any {
            ctx.input_mut(|i| i.consume_key(shift, egui::Key::W));
            state.all = true;
        } else if pressed_for_windows(ctx, egui::Modifiers::COMMAND, &left) {
            // The one the user opened or pressed in last, not what opened
            // on its own since: a script prompt, a permission question or a
            // window that came up while they worked elsewhere (#6032).
            // A difference from Firestorm, which closes the frontmost
            // window, a script dialog that came up on its own included
            // (see the module documentation).
            // With nothing of the user's, as before: a script prompt shows
            // over the windows, the newest first, then the window on top.
            let front = state.last_active(&windows).or_else(|| {
                state
                    .prompts
                    .iter()
                    .max_by_key(|(_, _, order)| *order)
                    .map(|(id, _, _)| *id)
                    .or(windows.last().copied())
            });
            if let Some(id) = front {
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W));
                state.target = Some((id, frame));
            }
        }
    }
    ctx.data_mut(|d| d.insert_temp(state_id(), state));
}

/// The user's presses of this frame: a click or a shortcut key (with Ctrl
/// or Alt, or a function key; Close Window and Close All aside) is their
/// last input. A key alone is not: typed text and the movement keys go on
/// all the time, and a window or prompt arriving meanwhile is not theirs.
/// A click in a script prompt's card, or else in a window, brings it
/// forward for Close Window.
fn note_presses(ctx: &egui::Context, state: &mut State) {
    let now = ctx.input(|i| i.time);
    let (clicks, keys) = ctx.input(|i| {
        let clicks: Vec<egui::Pos2> = i
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
                _ => None,
            })
            .collect();
        let keys = i.events.iter().any(|e| {
            matches!(e, egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                if !(*key == egui::Key::W && modifiers.command)
                    && (modifiers.command || modifiers.alt || is_function_key(*key)))
        });
        (clicks, keys)
    });
    if clicks.is_empty() && !keys {
        return;
    }
    state.last_input = now;
    for (order, pos) in (0_u32..).zip(clicks) {
        let Some(layer) = ctx.layer_id_at(pos) else {
            continue;
        };
        let prompt = state
            .prompt_rects
            .iter()
            .find(|(_, (on, rect))| *on == layer && rect.contains(pos))
            .map(|(id, _)| *id);
        if let Some(id) = prompt {
            state.active.insert(id, (now, order));
        } else if state.shown.iter().any(|(id, _)| *id == layer.id) {
            state.active.insert(layer.id, (now, order));
        }
    }
}

fn is_function_key(key: egui::Key) -> bool {
    use egui::Key::*;
    matches!(
        key,
        F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12 | F13 | F14 | F15 | F16 | F17 | F18 | F19 | F20
    )
}

/// In the pass of the window `id` outside the viewer's, before its fields
/// read their keys: Ctrl+W pressed there closes that window, the one with
/// the keyboard, and Ctrl+Shift+W every window, at the next frame of the
/// interface ([`begin`]), where what answers the key first still does
/// (Conversations closes its conversation shown). The key is taken: a field
/// there does not erase a word with it.
pub fn pressed_outside(ctx: &egui::Context, id: Id) {
    let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    let asked = if pressed_alone(ctx, egui::Key::W, shift) {
        ctx.input_mut(|i| i.consume_key(shift, egui::Key::W));
        None
    } else if pressed_alone(ctx, egui::Key::W, egui::Modifiers::COMMAND) {
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W));
        Some(id)
    } else {
        return;
    };
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<State>(state_id()).outside = Some((asked, frame)));
}

/// Ctrl+Shift+W is closing every window this frame. Conversations uses it
/// to close the window instead of the one conversation Ctrl+W closes.
pub fn closes_every_window(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<State>(state_id()).is_some_and(|state| state.all))
}

/// `key` was pressed this frame with exactly `modifiers` (Ctrl+Shift+W is
/// not Ctrl+W), not repeated.
fn pressed_alone(ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, modifiers: m, .. } if *k == key && m.matches_exact(modifiers))
        })
    })
}

/// Ctrl+W asks the window `id` to close on this frame, once. Ctrl+Shift+W
/// asks every window drawn on the last frame; each of them hears it.
pub fn take(ctx: &egui::Context, id: Id) -> bool {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<State>(state_id());
        if state.all {
            return listed(&state.shown, id, frame) || listed(&state.extra, id, frame) || listed_prompt(&state.prompts, id, frame);
        }
        let mine = state.target == Some((id, frame));
        if mine {
            state.target = None;
        }
        mine
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::elide_tests::Frames;

    #[test]
    fn ctrl_w_never_holds_movement_even_after_ctrl_is_released() {
        use crate::keybinds::{Action, Binding, KeyBindings};

        let ctrl = Mods {
            ctrl: true,
            ..Default::default()
        };
        let shifted = Mods { shift: true, ..ctrl };
        for (mods, code, letter) in [
            (ctrl, KeyCode::KeyW, "w"),
            (ctrl, KeyCode::KeyZ, "w"), // AZERTY
            (ctrl, KeyCode::KeyW, "W"),
            (ctrl, KeyCode::KeyW, "ц"), // egui's non-Latin fallback
            (shifted, KeyCode::KeyW, "w"),
            (shifted, KeyCode::KeyZ, "w"), // AZERTY Close All
        ] {
            let input = Input::key(code);
            let other = Input::key(KeyCode::ArrowDown);
            let key = NativeKey::Character(letter.into());
            let mut bindings = KeyBindings::default();
            let actions = [Action::Forward, Action::CamZoomIn, Action::PushToTalk, Action::HudDrag];
            for action in actions {
                bindings.set(action, 0, Some(Binding::captured(input.clone(), Mods::default())));
            }
            // A fresh shortcut press also cancels a stale hold. App filters movement repeats first.
            let mut down = HashSet::from([input.clone(), other.clone()]);
            for _ in 0..3 {
                assert!(take_native_key(&key, code, mods, &mut down));
                assert_eq!(down, HashSet::from([other.clone()]));
                for mods in [ctrl, shifted, Mods::default()] {
                    for action in actions {
                        assert!(!bindings.held(action, &down, mods), "{letter}: {action:?}");
                    }
                }
            }
            assert!(!bindings.held(Action::Forward, &down, Mods::default()));
            let _ = bindings.update_held_input(&mut down, &input, false, Mods::default());
            assert!(!bindings.held(Action::Forward, &down, Mods::default()));
            let _ = bindings.update_held_input(&mut down, &input, true, Mods::default());
            assert!(
                bindings.held(Action::Forward, &down, Mods::default()),
                "a fresh plain press still moves"
            );
        }
    }

    #[test]
    fn native_close_reservation_keeps_other_keys_and_modifier_combinations() {
        let input = Input::key(KeyCode::KeyW);
        for (letter, mods) in [
            ("w", Mods::default()),
            (
                "w",
                Mods {
                    ctrl: true,
                    alt: true,
                    shift: true,
                },
            ),
            (
                "w",
                Mods {
                    ctrl: true,
                    alt: true,
                    shift: false,
                },
            ),
            (
                "w",
                Mods {
                    alt: true,
                    ..Default::default()
                },
            ),
            (
                "z",
                Mods {
                    ctrl: true,
                    ..Default::default()
                },
            ), // AZERTY Ctrl+Z
            (
                "z",
                Mods {
                    ctrl: true,
                    shift: true,
                    alt: false,
                },
            ), // Ctrl+Shift+Z, including AZERTY's physical W key
        ] {
            let mut down = HashSet::from([input.clone()]);
            assert!(!take_native_key(
                &NativeKey::Character(letter.into()),
                KeyCode::KeyW,
                mods,
                &mut down
            ));
            assert!(down.contains(&input));
        }
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn w_left(ctx: &egui::Context) -> bool {
        ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::W, .. })))
    }

    /// Two windows, "right" raised over "left" unless `raise_left`, the
    /// keyboard in a field of "left" (with no window but `windows` false:
    /// the field alone). Returns the windows asked to close over the frames
    /// that follow `events`, and whether the key was left to the fields.
    fn press(raise_left: bool, windows: bool, events: Vec<egui::Event>) -> (Vec<&'static str>, bool) {
        let mut frames = Frames::new();
        let mut text = String::from("two words");
        let mut closed = Vec::new();
        let mut left_to_fields = false;
        let field = Id::unique("left_field");
        let mut frame = |frames: &mut Frames, events: Vec<egui::Event>, closed: &mut Vec<&'static str>, left: &mut bool| {
            frames.run(events, |ui| {
                let ctx = ui.ctx().clone();
                begin(&ctx);
                *left |= w_left(&ctx);
                if !windows {
                    ui.add(egui::TextEdit::singleline(&mut text).id(field));
                }
                for (name, x) in [("left", 0.0), ("right", 400.0)].into_iter().filter(|_| windows) {
                    let id = Id::unique(name);
                    egui::Window::new(name).id(id).fixed_pos(egui::pos2(x, 0.0)).show(&ctx, |ui| {
                        if name == "left" {
                            ui.add(egui::TextEdit::singleline(&mut text).id(field));
                        }
                    });
                    shown(&ctx, id);
                    if take(&ctx, id) {
                        closed.push(name);
                    }
                }
                ctx.memory_mut(|m| m.request_focus(field));
            });
        };
        let mut ignored = false;
        frame(&mut frames, Vec::new(), &mut closed, &mut ignored);
        frames.ctx.move_to_top(egui::LayerId::new(
            Order::Middle,
            Id::unique(if raise_left { "left" } else { "right" }),
        ));
        frame(&mut frames, Vec::new(), &mut closed, &mut ignored);
        frame(&mut frames, events, &mut closed, &mut left_to_fields);
        frame(&mut frames, Vec::new(), &mut closed, &mut left_to_fields);
        (closed, left_to_fields)
    }

    #[test]
    fn ctrl_w_closes_the_frontmost_window_before_any_field_reads_it() {
        let w = || vec![key(egui::Key::W, egui::Modifiers::COMMAND)];
        // the window on top, whichever has the keyboard; once
        assert_eq!(press(false, true, w()), (vec!["right"], false));
        assert_eq!(press(true, true, w()), (vec!["left"], false));
    }

    #[test]
    fn only_close_all_closes_a_registered_script_prompt_without_replying() {
        let id = Id::NULL.with(("script_prompt", 41_u64));
        let command = egui::Modifiers::COMMAND;
        for (mods, should_close) in [(command, false), (command | egui::Modifiers::SHIFT, true)] {
            let mut frames = Frames::new();
            frames.run(Vec::new(), |ui| {
                begin(ui.ctx());
                shown_extra(ui.ctx(), id);
            });
            let mut closed = false;
            frames.run(vec![key(egui::Key::W, mods)], |ui| {
                begin(ui.ctx());
                shown_extra(ui.ctx(), id);
                closed |= take(ui.ctx(), id);
            });
            assert_eq!(closed, should_close);
        }
    }

    /// A script prompt as a toast paints over the windows: Close Window
    /// takes the newest prompt, not the window behind it; Close All takes
    /// the window and every prompt.
    #[test]
    fn ctrl_w_closes_the_newest_script_prompt_over_a_window() {
        let mut frames = Frames::new();
        let window = Id::unique("window");
        let older = Id::NULL.with(("script_prompt", 1_u64));
        let newer = Id::NULL.with(("script_prompt", 2_u64));
        let mut closed: Vec<&'static str> = Vec::new();
        let frame = |frames: &mut Frames, events: Vec<egui::Event>, closed: &mut Vec<&'static str>| {
            frames.run(events, |ui| {
                let ctx = ui.ctx().clone();
                begin(&ctx);
                egui::Window::new("window")
                    .id(window)
                    .fixed_pos(egui::pos2(0.0, 0.0))
                    .show(&ctx, |_| {});
                shown(&ctx, window);
                shown_prompt(&ctx, older, 1);
                shown_prompt(&ctx, newer, 2);
                if take(&ctx, window) {
                    closed.push("window");
                }
                if take(&ctx, older) {
                    closed.push("older");
                }
                if take(&ctx, newer) {
                    closed.push("newer");
                }
            });
        };
        frame(&mut frames, Vec::new(), &mut closed);
        frame(&mut frames, vec![key(egui::Key::W, egui::Modifiers::COMMAND)], &mut closed);
        assert_eq!(closed, vec!["newer"]);
        // release W, or the next press is a repeat and does not close again
        frame(
            &mut frames,
            vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut closed,
        );
        closed.clear();
        frame(
            &mut frames,
            vec![key(egui::Key::W, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT)],
            &mut closed,
        );
        closed.sort_unstable();
        assert_eq!(closed, vec!["newer", "older", "window"]);
    }

    /// #6032: a script prompt and a window that came up on their own while
    /// the user worked in another window are not what Close Window takes;
    /// a click on one of them makes it the next.
    #[test]
    fn ctrl_w_closes_the_window_in_use_not_what_appeared_on_its_own() {
        let mut frames = Frames::new();
        let work = Id::unique("work");
        let late = Id::unique("late");
        let prompt = Id::NULL.with(("script_prompt", 7_u64));
        let mut open = vec!["work"];
        let frame = |frames: &mut Frames, events: Vec<egui::Event>, open: &mut Vec<&'static str>| {
            frames.run(events, |ui| {
                let ctx = ui.ctx().clone();
                begin(&ctx);
                for (name, id, x) in [("work", work, 0.0), ("late", late, 400.0)] {
                    if !open.contains(&name) {
                        continue;
                    }
                    egui::Window::new(name).id(id).fixed_pos(egui::pos2(x, 0.0)).show(&ctx, |ui| {
                        ui.add_space(80.0);
                    });
                    shown(&ctx, id);
                    if take(&ctx, id) {
                        open.retain(|n| *n != name);
                    }
                }
                if open.contains(&"prompt") {
                    shown_prompt(&ctx, prompt, 7);
                    if take(&ctx, prompt) {
                        open.retain(|n| *n != "prompt");
                    } else {
                        // a toast's card, over the other toasts' layer
                        egui::Area::new(Id::unique("notification_toasts"))
                            .fixed_pos(egui::pos2(800.0, 0.0))
                            .show(&ctx, |ui| {
                                let card = ui.allocate_exact_size(egui::vec2(200.0, 100.0), egui::Sense::hover()).0;
                                prompt_rect(&ctx, prompt, ui.layer_id(), card);
                            });
                    }
                }
            });
        };
        let click = |pos: egui::Pos2, pressed: bool| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        };
        let ctrl_w = |pressed: bool| {
            vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: if pressed { egui::Modifiers::COMMAND } else { egui::Modifiers::NONE },
            }]
        };
        // a window takes clicks from its second frame (egui's sizing pass)
        for _ in 0..3 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        // the user works in "work"
        frame(&mut frames, click(egui::pos2(30.0, 40.0), true), &mut open);
        frame(&mut frames, click(egui::pos2(30.0, 40.0), false), &mut open);
        // later, while they type (a key alone is no shortcut), a prompt and
        // a window come up on their own, over it
        for _ in 0..90 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        frame(&mut frames, vec![key(egui::Key::A, egui::Modifiers::NONE)], &mut open);
        for _ in 0..30 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        open.extend(["late", "prompt"]);
        for _ in 0..3 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        frame(&mut frames, ctrl_w(true), &mut open);
        frame(&mut frames, ctrl_w(false), &mut open);
        assert_eq!(open, vec!["late", "prompt"], "the window in use closes");
        // a click in the window that came up makes it the one in use
        frame(&mut frames, click(egui::pos2(430.0, 40.0), true), &mut open);
        frame(&mut frames, click(egui::pos2(430.0, 40.0), false), &mut open);
        frame(&mut frames, ctrl_w(true), &mut open);
        frame(&mut frames, ctrl_w(false), &mut open);
        assert_eq!(open, vec!["prompt"]);
        // a click in the prompt's card: the prompt (Close All aside)
        open.push("work");
        for _ in 0..3 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        frame(&mut frames, click(egui::pos2(30.0, 40.0), true), &mut open);
        frame(&mut frames, click(egui::pos2(30.0, 40.0), false), &mut open);
        frame(&mut frames, click(egui::pos2(850.0, 40.0), true), &mut open);
        frame(&mut frames, click(egui::pos2(850.0, 40.0), false), &mut open);
        frame(&mut frames, ctrl_w(true), &mut open);
        frame(&mut frames, ctrl_w(false), &mut open);
        assert_eq!(open, vec!["work"], "the prompt clicked last closes");
        // two clicks in one frame, the prompt's card then the window: the
        // window, clicked last (the prompt's rank does not win the tie)
        open.push("prompt");
        for _ in 0..3 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        let mut both = click(egui::pos2(850.0, 40.0), true);
        both.extend(click(egui::pos2(850.0, 40.0), false));
        both.extend(click(egui::pos2(30.0, 40.0), true));
        frame(&mut frames, both, &mut open);
        frame(&mut frames, click(egui::pos2(30.0, 40.0), false), &mut open);
        frame(&mut frames, ctrl_w(true), &mut open);
        frame(&mut frames, ctrl_w(false), &mut open);
        assert_eq!(open, vec!["prompt"], "the window clicked last in the frame closes");
        open.clear();
        open.push("prompt");
        for _ in 0..3 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        // nothing of the user's left: the prompt, as before
        frame(&mut frames, ctrl_w(true), &mut open);
        frame(&mut frames, ctrl_w(false), &mut open);
        assert!(open.is_empty());
    }

    /// A shortcut that raises a window already open (Ctrl+H on
    /// Conversations) makes it the window in use, as a click in it would.
    #[test]
    fn ctrl_w_closes_a_window_a_shortcut_raised() {
        let mut frames = Frames::new();
        let chat = Id::unique("chat");
        let other = Id::unique("other");
        let mut open = vec!["chat", "other"];
        let frame = |frames: &mut Frames, events: Vec<egui::Event>, open: &mut Vec<&'static str>| {
            frames.run(events, |ui| {
                let ctx = ui.ctx().clone();
                begin(&ctx);
                for (name, id, x) in [("chat", chat, 0.0), ("other", other, 400.0)] {
                    if !open.contains(&name) {
                        continue;
                    }
                    egui::Window::new(name).id(id).fixed_pos(egui::pos2(x, 0.0)).show(&ctx, |ui| {
                        ui.add_space(80.0);
                    });
                    shown(&ctx, id);
                    if take(&ctx, id) {
                        open.retain(|n| *n != name);
                    }
                }
            });
        };
        let click = |pos: egui::Pos2, pressed: bool| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        };
        for _ in 0..3 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        // the user clicks in "other", which comes on top
        frame(&mut frames, click(egui::pos2(430.0, 40.0), true), &mut open);
        frame(&mut frames, click(egui::pos2(430.0, 40.0), false), &mut open);
        for _ in 0..90 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        // Ctrl+H raises "chat", already open behind it
        frame(&mut frames, vec![key(egui::Key::H, egui::Modifiers::COMMAND)], &mut open);
        frames.ctx.move_to_top(egui::LayerId::new(Order::Middle, chat));
        frame(&mut frames, Vec::new(), &mut open);
        frame(&mut frames, vec![key(egui::Key::W, egui::Modifiers::COMMAND)], &mut open);
        assert_eq!(open, vec!["other"], "the window the shortcut raised closes");

        // a click raises "chat", and a click in "other" follows on the next
        // frame: the later click wins, the raise is no newer than its click
        open.push("chat");
        let release_w = egui::Event::Key {
            key: egui::Key::W,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(&mut frames, vec![release_w], &mut open);
        for _ in 0..90 {
            frame(&mut frames, Vec::new(), &mut open);
        }
        frame(&mut frames, click(egui::pos2(30.0, 40.0), true), &mut open);
        let mut both = click(egui::pos2(30.0, 40.0), false);
        both.extend(click(egui::pos2(430.0, 40.0), true));
        frame(&mut frames, both, &mut open);
        frame(&mut frames, click(egui::pos2(430.0, 40.0), false), &mut open);
        frame(&mut frames, vec![key(egui::Key::W, egui::Modifiers::COMMAND)], &mut open);
        assert_eq!(open, vec!["chat"], "the window clicked last closes");
    }

    #[test]
    fn other_keys_close_nothing() {
        for (event, w) in [
            (key(egui::Key::W, egui::Modifiers::ALT), true),
            (key(egui::Key::Q, egui::Modifiers::COMMAND), false),
            (
                key(
                    egui::Key::W,
                    egui::Modifiers::COMMAND | egui::Modifiers::ALT | egui::Modifiers::SHIFT,
                ),
                true,
            ),
        ] {
            assert_eq!(press(false, true, vec![event]), (Vec::new(), w));
        }
    }

    #[test]
    fn ctrl_shift_w_closes_every_window_before_a_field_reads_it() {
        let chord = || vec![key(egui::Key::W, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT)];
        assert_eq!(press(false, true, chord()), (vec!["left", "right"], false));
        assert_eq!(press(true, true, chord()), (vec!["left", "right"], false));
        // no window: the field keeps the chord
        assert_eq!(press(false, false, chord()), (Vec::new(), true));
    }

    #[test]
    fn the_real_minimap_closes_only_while_visible_including_in_mouselook() {
        use crate::ui::widgets::{HideKeep, hide_windows};
        let world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let p = crate::theme::Theme::default().palette();
        let cam = crate::ui::minimap::MapCamera {
            pos: glam::Vec3::ZERO,
            dir: glam::Vec3::Y,
            hfov: 1.0,
            far: 128.0,
            detached: false,
        };
        for keep in [None, Some(HideKeep::Mouselook), Some(HideKeep::Chat), Some(HideKeep::None)] {
            let visible = matches!(keep, None | Some(HideKeep::Mouselook));
            for mods in [egui::Modifiers::COMMAND, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT] {
                let mut frames = Frames::new();
                let mut map = crate::ui::minimap::MiniMap::default();
                let mut tiles = crate::ui::map_tiles::MapTiles::new();
                let mut options = crate::settings::MapSettings::default();
                let mut open = true;
                let mut frame = |frames: &mut Frames, events, open: &mut bool| {
                    let mut key_left = false;
                    frames.run(events, |ui| {
                        begin(ui.ctx());
                        key_left = w_left(ui.ctx());
                        map.window(ui.ctx(), &p, &world, &mut tiles, &cam, &mut options, open);
                    });
                    key_left
                };
                frame(&mut frames, Vec::new(), &mut open);
                if let Some(keep) = keep {
                    hide_windows(&frames.ctx, true, keep);
                }
                frame(&mut frames, Vec::new(), &mut open);
                let key_left = frame(&mut frames, vec![key(egui::Key::W, mods)], &mut open);
                assert_eq!(open, !visible, "a hidden map must survive either shortcut");
                assert_eq!(key_left, !visible, "a hidden map must leave the key for the focused widget");
            }
        }
    }

    #[test]
    fn ctrl_shift_w_closes_a_window_ctrl_w_does_not_pick() {
        let mut frames = Frames::new();
        let map = Id::unique("map");
        let mut closed = false;
        let frame = |frames: &mut Frames, events: Vec<egui::Event>, closed: &mut bool| {
            frames.run(events, |ui| {
                let ctx = ui.ctx().clone();
                begin(&ctx);
                if take(&ctx, map) {
                    *closed = true;
                }
                shown_extra(&ctx, map);
            });
        };
        frame(&mut frames, Vec::new(), &mut closed);
        frame(&mut frames, vec![key(egui::Key::W, egui::Modifiers::COMMAND)], &mut closed);
        assert!(!closed, "Ctrl+W leaves a surface outside the frontmost list");
        // release W, or the next press is a repeat and does not close again
        frame(
            &mut frames,
            vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut closed,
        );
        frame(
            &mut frames,
            vec![key(egui::Key::W, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT)],
            &mut closed,
        );
        assert!(closed);
    }

    /// The presses of `frames` in Command Search's field (`true`) or not,
    /// each with its release, as the system sends them; the frames that
    /// closed the window behind.
    fn closed_behind_the_palette(modifiers: egui::Modifiers, mac: bool, frames: &[&[bool]]) -> Vec<usize> {
        let behind = Id::unique("behind");
        let mut drawn = Frames::new();
        let mut closed = Vec::new();
        // two frames for the window to be there first
        for (n, presses) in [&[][..], &[][..]].iter().chain(frames).enumerate() {
            let mut events = Vec::new();
            for in_field in *presses {
                if *in_field {
                    leave_press(&drawn.ctx, &events);
                }
                events.push(key(egui::Key::W, modifiers));
                events.push(egui::Event::Key {
                    key: egui::Key::W,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers,
                });
            }
            crate::keybinds::adopt_mac_control_keys(&mut events, mac);
            let left = !presses.is_empty() && presses.iter().all(|in_field| *in_field);
            drawn.run(events, |ui| {
                begin(ui.ctx());
                if left {
                    assert!(w_left(ui.ctx()), "the field reads the key");
                }
                egui::Window::new("behind").id(behind).show(ui.ctx(), |ui| ui.label("behind"));
                shown(ui.ctx(), behind);
                if take(ui.ctx(), behind) {
                    closed.push(n - 2);
                }
            });
        }
        closed
    }

    #[test]
    fn a_press_left_to_a_field_closes_nothing_and_the_next_one_closes() {
        for modifiers in [egui::Modifiers::COMMAND, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT] {
            let closed = closed_behind_the_palette(modifiers, false, &[&[true], &[], &[false], &[], &[true, false]]);
            assert_eq!(closed, [2, 4], "{modifiers:?}");
        }
    }

    #[test]
    fn two_presses_left_to_a_field_in_one_frame_close_nothing() {
        // as egui-winit reports them: Control on a Mac is not Command yet
        let mac_control = egui::Modifiers::CTRL;
        let control = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
        for (modifiers, mac) in [(mac_control, true), (egui::Modifiers::COMMAND, true), (control, false)] {
            for modifiers in [modifiers, modifiers | egui::Modifiers::SHIFT] {
                let closed = closed_behind_the_palette(modifiers, mac, &[&[true, true], &[]]);
                assert!(closed.is_empty(), "{modifiers:?}, mac={mac}: {closed:?}");
            }
        }
    }

    #[test]
    fn without_a_window_the_field_keeps_ctrl_w() {
        // egui's own Ctrl+W then: the word before the cursor
        assert_eq!(
            press(false, false, vec![key(egui::Key::W, egui::Modifiers::COMMAND)]),
            (Vec::new(), true)
        );
    }
}
