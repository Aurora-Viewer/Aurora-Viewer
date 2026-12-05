// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llbutton.cpp, llui/llbutton.h, llui/llfloater.cpp, llui/llfloater.h,
//   llui/lllineeditor.cpp, llui/lllineeditor.h, llui/llslider.cpp,
//   llui/llslider.h, llui/lltextbase.cpp, llui/lltextbase.h,
//   llui/lltexteditor.cpp, llui/lltexteditor.h, llui/llui.cpp, llui/llui.h,
//   llui/llview.cpp, llui/lltabcontainer.cpp
//     Copyright (C) 2009-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   llui/llfolderviewitem.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Interface sounds caused by the widgets themselves, found from egui's
//! interaction state instead of at every call site, after Firestorm's llui:
//!
//! * LLButton::handleMouseUp: UISndClickRelease when a button released on
//!   itself (sound_flags defaults to MOUSE_UP, llview.cpp), which covers
//!   checkboxes, tabs, combo boxes and menu items (LLMenuItemGL), and when a
//!   button is committed from the keyboard (LLButton::onCommit).
//!   egui: a click-only widget (button, checkbox, selectable, combo...) got
//!   clicked. Text fields, sliders, maps and labels with selectable text
//!   also sense drags and stay silent, like LLLineEditor / LLTextBase.
//! * LLSlider::handleMouseDown / Up: UISndClick / UISndClickRelease around
//!   a slider drag.
//! * LLLineEditor / LLTextEditor: LLUI::reportBadKeystroke when a key does
//!   nothing in a text field (erase at the start, arrow past an end, typing
//!   past the length limit or in a read-only field).
//! * LLFloater::openFloater / closeFloater: UISndWindowOpen / Close when a
//!   floater appears / disappears (floaters register each frame they are
//!   shown with [`floater_shown`]); un-minimizing plays UISndWindowClose
//!   (LLFloater::setMinimized).
//!
//! Other UI code asks for a sound with [`request`], and a widget that
//! chooses its own click sound says so with [`click_sound`].

use crate::ui_sound::UiSound;
use egui::output::OutputEvent;
use egui::text_selection::CCursorRange;
use egui::{Context, Event, Id, Key, Role};
use std::collections::HashSet;

fn requests_id() -> Id {
    Id::unique("aurora_ui_sound_requests")
}

fn floaters_id() -> Id {
    Id::unique("aurora_ui_sound_floaters")
}

/// Plays `s` after this frame (gated by the sound settings).
pub fn request(ctx: &Context, s: UiSound) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<UiSound>>(requests_id()).push(s));
}

fn decided_id() -> Id {
    Id::unique("aurora_ui_sound_decided")
}

/// The click, left or right, of a widget that chooses its own sound (`None`:
/// silent) in place of the one `after` gives: a chat column's conversation
/// (it drags, which `pass_start` leaves silent for the text fields' sake)
/// and an inventory row (a selectable button, which egui reports clicked on
/// a left click only). Firestorm: LLTabContainer's tabs are buttons
/// (UISndClickRelease on release, nothing on a right click), and
/// LLFolderViewItem::handleMouseDown / handleRightMouseDown play UISndClick
/// on press, a left press only on a row not selected yet. Deliberate
/// difference: these sound on release, so a drag stays silent, and a right
/// click on a conversation clicks like the click-only widgets.
pub fn click_sound(r: &egui::Response, sound: Option<UiSound>) {
    if r.clicked() || r.secondary_clicked() {
        r.ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Id>>(decided_id()).push(r.id));
        if let Some(s) = sound {
            request(&r.ctx, s);
        }
    }
}

fn previews_id() -> Id {
    Id::unique("aurora_ui_sound_previews")
}

/// Plays the asset `id` whatever the settings (preview button, force_sound).
pub fn preview(ctx: &Context, id: uuid::Uuid) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<uuid::Uuid>>(previews_id()).push(id));
}

pub fn take_previews(ctx: &Context) -> Vec<uuid::Uuid> {
    ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<uuid::Uuid>>(previews_id())))
}

/// A floater is shown this frame (its open / close sounds).
pub fn floater_shown(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<HashSet<Id>>(floaters_id()).insert(id);
    });
}

/// Widgets that play the click sound when clicked from the keyboard.
fn keyboard_clickable(t: Role) -> bool {
    // (selectable labels are buttons since egui 0.37)
    matches!(
        t,
        Role::Button | Role::CheckBox | Role::RadioButton | Role::ComboBox | Role::DisclosureTriangle | Role::ColorWell
    )
}

/// Keys that do something in a text field (others, like Enter or Tab,
/// belong to the window).
fn edit_key(k: Key) -> bool {
    matches!(k, Key::Backspace | Key::Delete | Key::ArrowLeft | Key::ArrowRight)
}

#[derive(Default)]
pub struct SoundCues {
    /// Widgets clicked by the pointer this frame (all passes).
    clicked: Vec<Id>,
    /// Widget dragged at the last pass.
    dragged: Option<Id>,
    /// Slider being dragged (its press sound played).
    slider: Option<Id>,
    /// Text field focused before the frame, its cursor, and whether a key
    /// was pressed in it.
    text: Option<(Id, Option<CCursorRange>)>,
    text_keys: bool,
    floaters: Option<HashSet<Id>>,
}

impl SoundCues {
    /// Before running egui on `input`.
    pub fn before(&mut self, ctx: &Context, input: &egui::RawInput) {
        self.clicked.clear();
        self.text = ctx.memory(|m| m.focused()).and_then(|id| {
            let state = egui::text_edit::TextEditState::load(ctx, id)?;
            Some((id, state.cursor.char_range()))
        });
        self.text_keys = self.text.is_some()
            && input.events.iter().any(|e| match e {
                Event::Key { key, pressed: true, .. } => edit_key(*key),
                Event::Text(t) => !t.is_empty(),
                _ => false,
            });
    }

    /// At the start of each egui pass (the interaction of this frame; a
    /// discarded first pass keeps its click).
    pub fn pass_start(&mut self, ctx: &Context) {
        let (clicked, dragged) = ctx.interaction_snapshot(|s| (s.clicked, s.dragged));
        self.dragged = dragged;
        let Some(id) = clicked else {
            return;
        };
        let click_only = ctx.viewport(|v| {
            v.prev_pass
                .widgets
                .get(id)
                .is_some_and(|w| w.enabled && w.sense.senses_click() && !w.sense.senses_drag())
        });
        if click_only && !self.clicked.contains(&id) {
            self.clicked.push(id);
        }
    }

    /// After the frame: the sounds it caused. `in_world`: the world is shown,
    /// so floaters count (not at login, nor when they come back at arrival).
    pub fn after(&mut self, ctx: &Context, events: &[OutputEvent], in_world: bool) -> Vec<UiSound> {
        let mut out: Vec<UiSound> = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<UiSound>>(requests_id())));

        // a widget that chose its click sound gets no other; egui's Clicked
        // event of a selectable that drags would otherwise sound a second time
        let decided = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<Id>>(decided_id())));
        self.clicked.retain(|id| !decided.contains(id));
        let keyboard_click = decided.is_empty()
            && self.clicked.is_empty()
            && events
                .iter()
                .any(|e| matches!(e, OutputEvent::Clicked(i) if keyboard_clickable(i.role)));
        if !self.clicked.is_empty() || keyboard_click {
            out.push(UiSound::ClickRelease);
        }

        // sliders: press when a drag starts changing one, release at the end
        let slider_moved = events
            .iter()
            .any(|e| matches!(e, OutputEvent::ValueChanged(i) if i.role == Role::Slider));
        if let Some(s) = self.slider
            && self.dragged != Some(s)
        {
            self.slider = None;
            out.push(UiSound::ClickRelease);
        }
        if slider_moved && self.slider.is_none() && self.dragged.is_some() {
            self.slider = self.dragged;
            out.push(UiSound::Click);
        }

        // a key that did nothing in the focused text field
        if self.text_keys
            && let Some((id, before)) = self.text
            && ctx.memory(|m| m.focused()) == Some(id)
        {
            // egui reports a change for any editing key, even Backspace in
            // an empty field; prev_text_value is only set when the text changed
            let edited = events.iter().any(|e| {
                matches!(e, OutputEvent::ValueChanged(i)
                    if i.role == Role::TextInput && i.prev_text_value.is_some())
            });
            let after = egui::text_edit::TextEditState::load(ctx, id).and_then(|s| s.cursor.char_range());
            if !edited && after == before {
                out.push(UiSound::BadKeystroke);
            }
        }

        // floaters that appeared / disappeared
        let shown = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<HashSet<Id>>(floaters_id())));
        if in_world {
            if let Some(prev) = &self.floaters {
                if shown.difference(prev).next().is_some() {
                    out.push(UiSound::WindowOpen);
                }
                if prev.difference(&shown).next().is_some() {
                    out.push(UiSound::WindowClose);
                }
            }
            self.floaters = Some(shown);
        } else {
            self.floaters = None;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of a window with a focused single-line field holding
    /// `text`, receiving `events`; returns the sounds.
    fn frame(ctx: &Context, cues: &mut SoundCues, text: &mut String, events: Vec<Event>) -> Vec<UiSound> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
            events,
            ..Default::default()
        };
        cues.before(ctx, &raw);
        let mut out = ctx.run_ui(raw, |ui| {
            cues.pass_start(ui.ctx());
            let r = ui.add(egui::TextEdit::singleline(text).id(Id::unique("field")));
            r.request_focus();
        });
        // no renderer here (the font atlas would trip a debug assertion)
        out.textures_delta.clear();
        cues.after(ctx, &out.platform_output.events, true)
    }

    fn key(k: Key) -> Event {
        Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn bad_keystroke_only_when_nothing_changes() {
        let ctx = Context::default();
        let mut cues = SoundCues::default();
        let mut text = String::new();
        // focus the field first
        for _ in 0..3 {
            frame(&ctx, &mut cues, &mut text, vec![]);
        }
        assert!(frame(&ctx, &mut cues, &mut text, vec![key(Key::Backspace)]).contains(&UiSound::BadKeystroke));
        assert!(!frame(&ctx, &mut cues, &mut text, vec![Event::Text("ab".into())]).contains(&UiSound::BadKeystroke));
        assert_eq!(text, "ab");
        assert!(!frame(&ctx, &mut cues, &mut text, vec![key(Key::Backspace)]).contains(&UiSound::BadKeystroke));
        assert_eq!(text, "a");
        // the cursor is at the end: Right does nothing, Left moves
        assert!(frame(&ctx, &mut cues, &mut text, vec![key(Key::ArrowRight)]).contains(&UiSound::BadKeystroke));
        assert!(!frame(&ctx, &mut cues, &mut text, vec![key(Key::ArrowLeft)]).contains(&UiSound::BadKeystroke));
        assert!(frame(&ctx, &mut cues, &mut text, vec![key(Key::Backspace)]).contains(&UiSound::BadKeystroke));
    }

    /// The rows under test: a bare interaction (the chat column) or a
    /// selectable button (an inventory row of the Legacy style), sensing
    /// `sense`.
    #[derive(Clone, Copy, Debug)]
    enum Row {
        Interact(egui::Sense),
        Selectable(egui::Sense),
    }

    /// One frame of a `row` that asks for `sound` with `click_sound`,
    /// receiving `events`; returns the sounds.
    fn widget_frame(ctx: &Context, cues: &mut SoundCues, row: Row, sound: Option<UiSound>, events: Vec<Event>) -> Vec<UiSound> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
            events,
            ..Default::default()
        };
        cues.before(ctx, &raw);
        let mut out = ctx.run_ui(raw, |ui| {
            cues.pass_start(ui.ctx());
            let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(100.0, 20.0));
            let r = match row {
                Row::Interact(sense) => ui.interact(rect, Id::unique("row"), sense),
                Row::Selectable(sense) => ui.put(rect, egui::Button::selectable(false, "row").sense(sense)),
            };
            if ui.input(|i| i.key_pressed(Key::Tab)) {
                r.request_focus();
            }
            click_sound(&r, sound);
        });
        out.textures_delta.clear();
        cues.after(ctx, &out.platform_output.events, true)
    }

    fn pointer(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A left or right click, or Enter on the focused row, plays exactly the
    /// sound the row chose, or nothing, whatever the row; a drag plays
    /// nothing.
    #[test]
    fn a_row_plays_only_the_click_it_chose() {
        use egui::PointerButton::{Primary, Secondary};
        let at = egui::pos2(20.0, 20.0);
        let (drag, click) = (egui::Sense::click_and_drag(), egui::Sense::click());
        let rows = [
            Row::Interact(drag),
            Row::Interact(click),
            Row::Selectable(drag),
            Row::Selectable(click),
        ];
        for row in rows {
            for sound in [Some(UiSound::Click), Some(UiSound::ClickRelease), None] {
                let expected: Vec<UiSound> = sound.into_iter().collect();
                for b in [Primary, Secondary] {
                    let ctx = Context::default();
                    let mut cues = SoundCues::default();
                    widget_frame(&ctx, &mut cues, row, sound, vec![Event::PointerMoved(at)]);
                    widget_frame(&ctx, &mut cues, row, sound, vec![pointer(at, b, true)]);
                    let sounds = widget_frame(&ctx, &mut cues, row, sound, vec![pointer(at, b, false)]);
                    assert_eq!(sounds, expected, "{row:?} {sound:?} {b:?}");
                }
                if let Row::Selectable(_) = row {
                    let ctx = Context::default();
                    let mut cues = SoundCues::default();
                    widget_frame(&ctx, &mut cues, row, sound, vec![key(Key::Tab)]);
                    widget_frame(&ctx, &mut cues, row, sound, vec![]);
                    let sounds = widget_frame(&ctx, &mut cues, row, sound, vec![key(Key::Enter)]);
                    assert_eq!(sounds, expected, "Enter: {row:?} {sound:?}");
                }
            }
        }
        for row in [Row::Interact(drag), Row::Selectable(drag)] {
            let ctx = Context::default();
            let mut cues = SoundCues::default();
            let away = egui::pos2(80.0, 80.0);
            let sound = Some(UiSound::Click);
            widget_frame(&ctx, &mut cues, row, sound, vec![Event::PointerMoved(at)]);
            widget_frame(&ctx, &mut cues, row, sound, vec![pointer(at, Primary, true)]);
            widget_frame(&ctx, &mut cues, row, sound, vec![Event::PointerMoved(away)]);
            let sounds = widget_frame(&ctx, &mut cues, row, sound, vec![pointer(away, Primary, false)]);
            assert!(sounds.is_empty(), "{row:?}: {sounds:?}");
        }
    }
}
