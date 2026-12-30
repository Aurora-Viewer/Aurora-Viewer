// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatertoybox.cpp, newview/llfloatertoybox.h
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Undo and redo while the interface is edited. An Aurora addition: the
//! Legacy Viewer's toolbar window (LLFloaterToybox,
//! indra/newview/llfloatertoybox.cpp) has none, and a wrong drop or a wrong
//! interface loaded could only be put right by hand.
//!
//! A step is the whole layout as it was: the bars' settings and where the
//! floating blocks stand (a window's place in `ui_layout.ron`, not a
//! setting). It is taken by comparing the layout at the end of each edited
//! frame with the one before, so every way of changing it counts: the
//! edits, Reset to defaults, Clear all and the interfaces loaded alike. A
//! drag, a slider or a typed name is one step, kept once no pointer is down,
//! no field has the keyboard and a frame went by without a change: what the
//! frame's start completes after an edit (the bars Reset to defaults leaves
//! to compose, the gaps made one) belongs to that edit's step. A new press
//! of a pointer also ends it, a field keeping the keyboard through a drag.
//!
//! What also changes outside editing is no step and stays as it is on undo:
//! the lock, the floating blocks shown or hidden, the fixed blocks their
//! shortcut hid, the one-time migrations, and a floating block moved without
//! a hand on it (the viewer's window resized, a block kept on the screen,
//! a pointer pressed elsewhere): the older steps that had it at its old
//! place take its new one. A block the live layout no longer has, or whose
//! shortcut it lost, comes back shown or hidden as the step had it; one the
//! restored layout gives no shortcut shows.
//! An interface loaded also writes the bars' look and the other Aurora or
//! Legacy styles, which interface is chosen and, for the notice's offer and
//! "Previous interface" (`notice`), the bars kept (`Load`): those go back and
//! forth with its step, each preference only while it keeps what the load
//! gave it, and a redo writes again only what the undo put back. The chat
//! thumbnails the app sets when the Conversations button leaves the bars or
//! comes back go with that edit's step the same way. A change still under
//! way when an interface is loaded (a name being typed) is a step before it. The history
//! lasts while the viewer runs; a layout changed while the editor was closed
//! (an interface loaded from its block, even onto the same bars, a floating
//! block dragged) starts it again.

use super::{ToolbarSettings, ToolbarUi, floating};
use crate::keybinds::EditHistory;
use crate::settings::Settings;
use crate::ui::widgets;
use egui::Pos2;
use std::collections::BTreeMap;

/// The steps kept each way.
pub(super) const DEPTH: usize = 100;

/// Below this, a floating block has not moved (anchoring rounds its place).
const MOVE_TOLERANCE: f32 = 0.5;

/// Where each floating block stands, by its drawer id.
pub(super) type Places = BTreeMap<String, Pos2>;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Snapshot {
    pub settings: ToolbarSettings,
    pub places: Places,
}

/// What an interface loaded wrote beside the bars (`Preset::apply`,
/// `profile::apply`, the notice's offer and "Previous interface" of
/// `notice`): the preferences as they `was` and as the load `made` them.
/// Only the fields of `loaded_fields!` are read.
#[derive(Clone, Debug)]
pub(crate) struct Load {
    was: Box<Settings>,
    made: Box<Settings>,
}

/// Every preference an interface loaded writes besides the bars:
/// `options::set_look` (Preferences › Aurora's looks, through
/// `Preset::apply`), the chosen interface, the bug button and the
/// conversations' thumbnails (`Preset::apply`), the bars' base
/// (`profile::apply`) and the bars kept for "Previous interface"
/// (`notice::answer`, `notice::restore`): undone, that button and its bars
/// are back. `a_load_takes_back_every_preference_it_wrote` fails on one
/// written there and missing here.
macro_rules! loaded_fields {
    ($($($field:ident).+),* $(,)?) => {
        impl Load {
            fn changes(&self) -> bool {
                $(self.was.$($field).+ != self.made.$($field).+)||*
            }

            /// The preferences back as they were, each one only while it
            /// keeps what the load gave it. Returns the way back: the
            /// preferences taken back, and only those, made again (a
            /// preference changed since the load stays as it is both ways).
            pub(crate) fn take_back(&self, settings: &mut Settings) -> Self {
                let mut again = Self {
                    was: Box::new(settings.clone()),
                    made: Box::new(settings.clone()),
                };
                $(if settings.$($field).+ == self.made.$($field).+ {
                    again.was.$($field).+ = self.made.$($field).+.clone();
                    again.made.$($field).+ = self.was.$($field).+.clone();
                    settings.$($field).+ = self.was.$($field).+.clone();
                })*
                again
            }
        }
    };
}

loaded_fields!(
    chat_style,
    classic_name_tags,
    lookat.style,
    lookat.aim,
    beams.style,
    notifications_style,
    world_map_style,
    classic_bars,
    classic_people,
    classic_profiles,
    photo_window,
    classic_about_land,
    classic_search,
    classic_region_estate,
    classic_inventory,
    classic_outfit_gallery,
    build.legacy_window,
    classic_places,
    destinations_style,
    classic_pay_window,
    legacy_money_tracker,
    classic_controls,
    classic_restart_alert,
    classic_chat_lines,
    chat_show_usernames,
    classic_rez_effect,
    classic_hover_tips,
    predict_own_motion,
    water_effects.enabled,
    synchronize_animations,
    colored_sky_ambient,
    toolbar_selection,
    show_bug_report,
    chat_thumbnails,
    toolbar_previous,
);

impl Load {
    pub(crate) fn new(was: &Settings, made: &Settings) -> Self {
        Self {
            was: Box::new(was.clone()),
            made: Box::new(made.clone()),
        }
    }

    /// The other way: what the undo takes back, made again by the redo
    /// (narrowed by `History::taken_back` to what it did take back).
    fn reversed(&self) -> Self {
        Self {
            was: self.made.clone(),
            made: self.was.clone(),
        }
    }

    /// Two loads in one step: from the first's start to the second's end.
    fn then(self, next: Self) -> Self {
        Self {
            was: self.was,
            made: next.made,
        }
    }
}

/// A layout to go back (or forward) to, and the preferences an interface
/// loaded on the way changed (`Load::take_back` brings back this side's).
#[derive(Clone, Debug)]
struct Step {
    snapshot: Snapshot,
    load: Option<Load>,
}

#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The layout last seen, and its comparable form (`layout_only`).
    seen: Option<(Snapshot, ToolbarSettings)>,
    /// The layout before the change under way (a drag not released yet).
    before: Option<Snapshot>,
    /// What an interface loaded in the change under way wrote besides.
    load: Option<Load>,
    /// The editor was open on the last frame seen.
    editing: bool,
    /// The layout changed while the editor was closed: a floating block
    /// dragged, an interface loaded.
    changed_outside: bool,
    /// The way the last step went when it took a load back: the other
    /// stack's top waits for `taken_back`.
    reversed: Option<EditHistory>,
    /// The pointer held (or released this frame) was pressed on a floating
    /// block: only then does a block that moves move by hand.
    held: bool,
    /// A pointer was pressed this frame (`pressed`).
    pressed: bool,
}

impl History {
    /// One edited frame's layout. `settled`: no pointer is down and no
    /// field has the keyboard. `by_hand`: a block is in the hand (`in_hand`), so a floating
    /// block that moves is being dragged. The change under way is one step
    /// on the first settled frame that changes nothing, or on a frame that
    /// changes nothing after a fresh press (`pressed`).
    pub(super) fn observe(&mut self, settings: &ToolbarSettings, places: &Places, settled: bool, by_hand: bool) {
        let resumed = !std::mem::replace(&mut self.editing, true);
        let pressed = std::mem::take(&mut self.pressed);
        let changed_outside = std::mem::take(&mut self.changed_outside);
        // the usual frame has the very settings last seen: their comparable
        // form is the one kept (None), and nothing is copied
        let same = self.seen.as_ref().is_some_and(|(seen, _)| seen.settings == *settings);
        let key = (!same).then(|| layout_only(settings));
        match self.seen.as_mut() {
            Some((seen, seen_key))
                if key.as_ref().is_none_or(|key| key == seen_key)
                    && !(by_hand && moved(&seen.places, places))
                    && !(resumed && changed_outside) =>
            {
                // nothing edited: what changes outside editing, and the
                // blocks drawn for the first time or moved by the window,
                // follow
                if !same {
                    seen.settings.clone_from(settings);
                }
                self.follow(places);
                if settled || pressed {
                    self.settle();
                }
            }
            Some(_) if resumed => {
                self.undo.clear();
                self.redo.clear();
                self.before = None;
                self.load = None;
                self.seen = Some(seen_now(settings, places, key));
            }
            Some(_) => {
                if let Some((seen, _)) = self.seen.take() {
                    self.before.get_or_insert(seen);
                }
                self.seen = Some(seen_now(settings, places, key));
            }
            None => self.seen = Some(seen_now(settings, places, key)),
        }
    }

    /// A frame with the editor closed: the change under way is kept, and
    /// a floating block dragged now starts the history again on reopening.
    pub(super) fn closed(&mut self, places: &Places, by_hand: bool) {
        if std::mem::replace(&mut self.editing, false) {
            self.settle();
        }
        if self.seen.as_ref().is_some_and(|(seen, _)| moved(&seen.places, places)) {
            if by_hand {
                self.changed_outside = true;
            } else {
                self.follow(places);
            }
        }
    }

    /// The blocks drawn for the first time, or moved past anchoring's
    /// rounding by something other than a hand (the viewer's window
    /// resized, a block kept on the screen), taken where they are now; a
    /// step that had a block where it stood moves it along, so that undoing
    /// another change leaves it where the window put it.
    fn follow(&mut self, now: &Places) {
        let Self {
            seen, undo, redo, before, ..
        } = self;
        let Some((seen, _)) = seen.as_mut() else { return };
        for (id, pos) in now {
            let Some(was) = seen.places.get(id).copied() else {
                seen.places.insert(id.clone(), *pos);
                continue;
            };
            if (was - *pos).length() <= MOVE_TOLERANCE {
                continue;
            }
            seen.places.insert(id.clone(), *pos);
            let steps = undo.iter_mut().chain(redo.iter_mut()).map(|step| &mut step.snapshot);
            for snapshot in steps.chain(before.as_mut()) {
                if let Some(at) = snapshot.places.get_mut(id)
                    && (*at - was).length() <= MOVE_TOLERANCE
                {
                    *at = *pos;
                }
            }
        }
    }

    /// Whether a floating block is in the hand this frame: `pressed_on_block`
    /// on the frame a pointer is pressed (whether a block is the window on
    /// top where it went down), `down` while one is held or released. A
    /// pointer held elsewhere (a slider resizing the interface, the Undo
    /// button clicked again) leaves the blocks the window moves to `follow`.
    pub(super) fn in_hand(&mut self, pressed_on_block: Option<bool>, down: bool) -> bool {
        match pressed_on_block {
            Some(on_block) => self.held = on_block,
            None if !down => self.held = false,
            None => {}
        }
        down && self.held
    }

    /// A pointer pressed this frame, before its `observe`: a change still
    /// under way is a step before what the press starts, should that frame
    /// change nothing. A field keeping the keyboard (the editor's search, a
    /// name typed) holds a change open until then, and a drag gives the
    /// focus back only on a click, so two drops in a row would be one step.
    pub(super) fn pressed(&mut self) {
        self.pressed = true;
    }

    /// An interface loaded while editing: what it wrote besides the bars
    /// goes with the change it makes, a step even when the bars stay. A
    /// change still under way (a name typed, the interface clicked at
    /// once: no frame settled between) is a step before it, not part of
    /// its.
    pub(super) fn loaded(&mut self, load: Load) {
        if self.editing {
            self.settle();
        }
        self.wrote(load);
    }

    /// The change under way wrote preferences besides the bars (the chat
    /// thumbnails the app sets when the Conversations button leaves them
    /// or comes back): they go with its step, as a load's.
    pub(super) fn wrote(&mut self, load: Load) {
        if !self.editing {
            // its bars may be the same: what it wrote besides still makes
            // the steps before it wrong
            self.changed_outside |= load.changes();
            return;
        }
        if self.before.is_none() {
            self.before = self.seen.as_ref().map(|(seen, _)| seen.clone());
        }
        self.load = Some(match self.load.take() {
            Some(first) => first.then(load),
            None => load,
        });
    }

    /// The layout to go back (or forward) to, the one shown now kept for
    /// the other way, and the load whose preferences to take back.
    pub(super) fn step(&mut self, history: EditHistory) -> Option<(Snapshot, Option<Load>)> {
        self.settle();
        let (from, to) = match history {
            EditHistory::Undo => (&mut self.undo, &mut self.redo),
            EditHistory::Redo => (&mut self.redo, &mut self.undo),
        };
        let target = from.pop()?;
        self.reversed = target.load.is_some().then_some(history);
        if let Some((current, _)) = self.seen.take() {
            push(
                to,
                Step {
                    snapshot: current,
                    load: target.load.as_ref().map(Load::reversed),
                },
            );
        }
        self.seen = Some((target.snapshot.clone(), layout_only(&target.snapshot.settings)));
        Some((target.snapshot, target.load))
    }

    /// What the load of the last step took back (`Load::take_back`): only
    /// that is made again the other way.
    pub(super) fn taken_back(&mut self, again: Load) {
        let stack = match self.reversed.take() {
            Some(EditHistory::Undo) => &mut self.redo,
            Some(EditHistory::Redo) => &mut self.undo,
            None => return,
        };
        if let Some(step) = stack.last_mut()
            && step.load.is_some()
        {
            step.load = Some(again);
        }
    }

    #[cfg(test)]
    pub(super) fn depth(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    /// The change under way kept as one step; a new step forgets what
    /// could be redone.
    fn settle(&mut self) {
        let Some(before) = self.before.take() else { return };
        // kept even when it wrote nothing besides the bars: its undo is
        // still a load's, which leaves the chat thumbnails as they are
        let load = self.load.take();
        let Some((seen, seen_key)) = &self.seen else { return };
        // a block dragged back where it was leaves no step
        if layout_only(&before.settings) != *seen_key || moved(&before.places, &seen.places) || load.as_ref().is_some_and(Load::changes) {
            push(&mut self.undo, Step { snapshot: before, load });
            self.redo.clear();
        }
    }
}

/// The windows with a history of their own: Ctrl+Z is theirs while one is
/// in front of the editor, or has the system's focus in its own window
/// outside the viewer's. Not the Director: its keyboard follows the last
/// click, not its place (`App::director_has_undo`, the `keys` of
/// `track_history`), and one in front without it would leave Ctrl+Z to no
/// history.
const OWN_HISTORY: [&str; 7] = [
    crate::build::ui::INSPECTOR_ID,
    crate::build::ui::TOOL_WINDOWS[0],
    crate::build::ui::TOOL_WINDOWS[1],
    crate::build::ui::TOOL_WINDOWS[2],
    crate::build::ui::TOOL_WINDOWS[3],
    crate::ik_edit::poser::FULL_WINDOW,
    crate::ik_edit::poser::COMPACT_WINDOW,
];

impl ToolbarUi {
    /// After the frame's edits (`commit_with_menus`, the shortcuts'
    /// fallback): the layout noted, and an undo or redo asked for, by the
    /// editor's title buttons or Ctrl+Z / Ctrl+Y, applied. `keys`: no web
    /// page, media face or the Director has the keyboard, whose native keys
    /// egui also holds. Returns whether the settings changed, to be saved;
    /// the preferences of an interface loaded are the app's to take back
    /// (`take_load_back`, then `load_taken_back`).
    pub fn track_history(&mut self, ctx: &egui::Context, settings: &mut ToolbarSettings, keys: bool) -> bool {
        let now = places(ctx, settings);
        // the release counts: a block dragged lands on the frame after the
        // pointer moved (`move_floater`)
        let (pressed_at, down) = ctx.input(|i| {
            (
                i.pointer.press_origin().filter(|_| fresh_press(&i.pointer)),
                i.pointer.any_down() || i.pointer.any_released(),
            )
        });
        let by_hand = self
            .history
            .in_hand(pressed_at.map(|at| on_floating_block(ctx, settings, at)), down);
        if !self.open {
            self.history.closed(&now, by_hand);
            self.history_request = None;
            return false;
        }
        let settled = !down && !ctx.egui_wants_keyboard_input() && !Self::dragging(ctx);
        if pressed_at.is_some() {
            self.history.pressed();
        }
        self.history.observe(settings, &now, settled, by_hand);
        let asked = match self.history_request.take() {
            Some(request) => Some((request, None)),
            // popped out, the editor takes its keys in its own window
            // (`outside_key`), not in the viewer's
            None if keys && !crate::outside::native(ctx, egui::Id::unique(super::editor::WINDOW)) => {
                self.history_key(ctx).map(|(request, key)| (request, Some(key)))
            }
            None => None,
        };
        let Some((request, key)) = asked else {
            return false;
        };
        // a key with nothing to undo goes on to what is behind the editor
        let Some((target, load)) = self.history.step(request) else {
            return false;
        };
        // every undo or redo of the frame, not only the one applied: a
        // second pressed in the same frame (a slow one) would otherwise
        // reach the window behind, the build tools' history
        if key.is_some() {
            consume_history_keys(ctx);
        }
        let mut restored = target.settings;
        // the frame's settings, the lock set aside included: `restore_lock`
        // puts it back as for any edit
        carry_live(&mut restored, settings);
        *settings = restored;
        place(ctx, &target.places, &now);
        self.load_back = load;
        // the selection and the open settings windows may name what is gone
        self.profile_applied(ctx);
        true
    }

    /// An interface was loaded (`Preset::apply`, `profile::apply`): the
    /// preferences before and after, undone with its step while editing.
    pub(crate) fn interface_loaded(&mut self, was: &Settings, made: &Settings) {
        self.history.loaded(Load::new(was, made));
    }

    /// The frame's edit wrote preferences besides the bars (the chat
    /// thumbnails that follow the Conversations button): the preferences
    /// before and after, undone with the edit's step.
    pub(crate) fn edit_wrote(&mut self, was: &Settings, made: &Settings) {
        self.history.wrote(Load::new(was, made));
    }

    /// The preferences an undo or redo of an interface loaded takes back,
    /// for the app to apply (and save) as a load's.
    pub(crate) fn take_load_back(&mut self) -> Option<Load> {
        self.load_back.take()
    }

    /// An undo or redo of this frame takes an interface loaded back: the
    /// conversations' thumbnails are the load's, not the bars'.
    pub(crate) fn load_pending(&self) -> bool {
        self.load_back.is_some()
    }

    /// What `Load::take_back` did take back, for the other way.
    pub(crate) fn load_taken_back(&mut self, again: Load) {
        self.history.taken_back(again);
    }

    /// Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z in the editor popped out in its own
    /// window, whose keys the viewer's window never gets: from inside it
    /// (`ctx` is its own). None while a field has the keyboard, a menu is
    /// open, a button is dragged, a shortcut is being recorded, or a dialog
    /// waits in the viewer's window (`viewer_modal`: Restore defaults' or
    /// Clear all's confirmation, an interface's Save or Delete).
    /// Taken even with nothing to undo: nothing else in that window wants it.
    pub(super) fn outside_key(&self, ctx: &egui::Context, viewer_modal: bool) -> Option<EditHistory> {
        if viewer_modal
            || self.confirm.is_some()
            || self.shortcut_editing()
            || Self::dragging(ctx)
            || ctx.egui_wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
        {
            return None;
        }
        let (history, (key, modifiers)) = pressed_history(ctx)?;
        ctx.input_mut(|i| i.consume_key(modifiers, key));
        Some(history)
    }

    /// A press that the editor popped out in its own window hands on to the
    /// viewer's handling (no field of its own reads it) is its undo or
    /// redo: kept from the animation timeline, the Director and the build
    /// tools behind it, which would undo an edit of their own with the same
    /// press (`outside_key` takes it in the editor's own pass). `from`: the
    /// window the press came from, which a frame's focus may not show yet.
    pub(crate) fn keeps_outside_key(&self, from: egui::ViewportId, key: egui::Key, mods: crate::keybinds::Mods) -> bool {
        self.open && from == crate::outside::viewport(egui::Id::unique(super::editor::WINDOW)) && EditHistory::from_key(key, mods).is_some()
    }

    /// Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z, as the poser takes them
    /// (`ik_edit::poser::ui`), not consumed yet: none while a field keeps
    /// its own history, a menu or a dialog is open, a button is dragged, a
    /// shortcut is being recorded, or a window with a history of its own is
    /// in front.
    fn history_key(&self, ctx: &egui::Context) -> Option<(EditHistory, (egui::Key, egui::Modifiers))> {
        if self.shortcut_editing()
            || Self::dragging(ctx)
            || ctx.egui_wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
            || ctx.memory(|m| m.top_modal_layer()).is_some()
            || OWN_HISTORY.iter().any(|window| {
                let id = egui::Id::unique(window);
                widgets::floater_above(ctx, window, super::editor::WINDOW)
                    || (crate::outside::native(ctx, id) && crate::outside::in_focus(ctx, id))
            })
        {
            return None;
        }
        pressed_history(ctx)
    }
}

/// The frame's first press of an undo or redo key, not consumed.
fn pressed_history(ctx: &egui::Context) -> Option<(EditHistory, (egui::Key, egui::Modifiers))> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match *e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } => EditHistory::from_key(key, history_mods(m)).map(|h| (h, (key, m))),
            _ => None,
        })
    })
}

/// A pointer pressed with no other button already held: a second button
/// pressed in the middle of a drag neither ends its step nor changes what
/// is in the hand.
fn fresh_press(pointer: &egui::PointerState) -> bool {
    use egui::PointerButton as B;
    pointer.any_pressed()
        && [B::Primary, B::Secondary, B::Middle, B::Extra1, B::Extra2]
            .into_iter()
            .all(|b| !pointer.button_down(b) || pointer.button_pressed(b))
}

/// Removes every Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z pressed this frame.
fn consume_history_keys(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        i.events.retain(|e| match *e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } => EditHistory::from_key(key, history_mods(m)).is_none(),
            _ => true,
        });
    });
}

fn history_mods(m: egui::Modifiers) -> crate::keybinds::Mods {
    crate::keybinds::Mods {
        ctrl: m.command || m.ctrl,
        shift: m.shift,
        alt: m.alt,
    }
}

fn snapshot(settings: &ToolbarSettings, places: &Places) -> Snapshot {
    Snapshot {
        settings: settings.clone(),
        places: places.clone(),
    }
}

/// The layout seen this frame with its comparable form: `key` when the
/// frame worked it out, `layout_only` otherwise.
fn seen_now(settings: &ToolbarSettings, places: &Places, key: Option<ToolbarSettings>) -> (Snapshot, ToolbarSettings) {
    (snapshot(settings, places), key.unwrap_or_else(|| layout_only(settings)))
}

fn push(steps: &mut Vec<Step>, step: Step) {
    steps.push(step);
    if steps.len() > DEPTH {
        steps.remove(0);
    }
}

/// A block standing in both that is not where it was.
fn moved(before: &Places, now: &Places) -> bool {
    before
        .iter()
        .any(|(id, a)| now.get(id).is_some_and(|b| (*a - *b).length() > MOVE_TOLERANCE))
}

/// The settings with what changes outside editing set aside, to compare.
fn layout_only(settings: &ToolbarSettings) -> ToolbarSettings {
    let mut key = settings.clone();
    carry_live(&mut key, &ToolbarSettings::default());
    key.hidden_blocks.clear();
    for floating in key.drawers.values_mut().filter_map(|drawer| drawer.floating.as_mut()) {
        floating.shown = true;
    }
    key
}

/// What changes outside editing, taken from `live` into a restored layout.
/// A floating block `live` does not have keeps the restored state, and so
/// does a fixed block whose shortcut `live` lost (Restore defaults, Clear
/// all): hidden by it then, it comes back hidden. A block the restored
/// layout gives no shortcut shows, as `shortcuts::forget_removed` has it.
pub(super) fn carry_live(restored: &mut ToolbarSettings, live: &ToolbarSettings) {
    restored.locked = live.locked;
    restored.vr_button_migrated = live.vr_button_migrated;
    restored.director_button_migrated = live.director_button_migrated;
    restored.command_search_button_migrated = live.command_search_button_migrated;
    restored.import_bar_filled = live.import_bar_filled;
    restored.import_shortcut_given = live.import_shortcut_given;
    restored.composed = live.composed;
    restored.chat_composed = live.chat_composed;
    let hidden = std::mem::replace(&mut restored.hidden_blocks, live.hidden_blocks.clone());
    restored
        .hidden_blocks
        .extend(hidden.into_iter().filter(|key| !live.shortcuts.contains_key(key)));
    let shortcuts = &restored.shortcuts;
    restored.hidden_blocks.retain(|key| shortcuts.contains_key(key));
    for (id, drawer) in &mut restored.drawers {
        if let (Some(floating), Some(shown)) = (
            drawer.floating.as_mut(),
            live.drawers.get(id).and_then(|drawer| drawer.floating.as_ref()).map(|f| f.shown),
        ) {
            floating.shown = shown;
        }
    }
}

/// Where the floating blocks drawn so far stand.
pub(super) fn places(ctx: &egui::Context, settings: &ToolbarSettings) -> Places {
    ctx.memory(|m| {
        settings
            .drawers
            .iter()
            .filter(|(_, drawer)| drawer.floating.is_some())
            .filter_map(|(id, _)| {
                let rect = m.area_rect(egui::Id::unique(floating::window_id(id).as_str()))?;
                Some((id.clone(), rect.min))
            })
            .collect()
    })
}

/// A floating block is the window on top at `at`.
fn on_floating_block(ctx: &egui::Context, settings: &ToolbarSettings, at: Pos2) -> bool {
    ctx.layer_id_at(at).is_some_and(|layer| {
        settings
            .drawers
            .iter()
            .any(|(id, drawer)| drawer.floating.is_some() && layer.id == egui::Id::unique(floating::window_id(id).as_str()))
    })
}

/// The floating blocks back where `target` had them.
pub(super) fn place(ctx: &egui::Context, target: &Places, now: &Places) {
    for (id, pos) in target {
        if now.get(id).is_none_or(|at| (*at - *pos).length() > MOVE_TOLERANCE) {
            crate::ui::widgets::move_floater(ctx, &floating::window_id(id), *pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::skin::{Layout, ToolButton};
    use crate::ui::toolbar::drawers::{Drawer, Floating};
    use crate::ui::toolbar::notice;
    use crate::ui::toolbar::presets::Preset;

    fn layout(commands: &[&str]) -> ToolbarSettings {
        ToolbarSettings {
            top: commands
                .iter()
                .map(|command| ToolButton {
                    command: (*command).into(),
                    icon: String::new(),
                    tooltip: String::new(),
                })
                .collect(),
            ..Default::default()
        }
    }

    fn commands(settings: &ToolbarSettings) -> Vec<&str> {
        settings.top.iter().map(|button| button.command.as_str()).collect()
    }

    /// A change, then the frame after it that changes nothing.
    fn edit(history: &mut History, settings: &ToolbarSettings, places: &Places) {
        history.observe(settings, places, true, false);
        history.observe(settings, places, true, false);
    }

    fn json(settings: &Settings) -> serde_json::Value {
        serde_json::to_value(settings).expect("settings serialize")
    }

    #[test]
    fn each_settled_change_is_one_step_back_and_forth() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a"]), &none);
        edit(&mut history, &layout(&["a", "b"]), &none);
        edit(&mut history, &layout(&["a", "b", "c"]), &none);
        assert_eq!(history.depth(), (2, 0));
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(commands(&back.settings), ["a", "b"]);
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(commands(&back.settings), ["a"]);
        assert!(history.step(EditHistory::Undo).is_none(), "nothing before the first layout");
        let (forward, _) = history.step(EditHistory::Redo).expect("a step");
        assert_eq!(commands(&forward.settings), ["a", "b"]);
        assert_eq!(history.depth(), (1, 1));
    }

    #[test]
    fn a_change_under_way_is_one_step_once_released() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a"]), &none);
        // a drag (or a typed name) changing the layout on every frame
        history.observe(&layout(&["a", "b"]), &none, false, true);
        history.observe(&layout(&["b", "a"]), &none, false, true);
        history.observe(&layout(&["b", "a", "c"]), &none, false, true);
        assert_eq!(history.depth(), (0, 0), "nothing kept while the pointer is down");
        history.observe(&layout(&["b", "a", "c"]), &none, true, false);
        assert_eq!(history.depth(), (1, 0));
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(commands(&back.settings), ["a"]);
    }

    /// A field keeping the keyboard (the editor's search box) holds a change
    /// open; the next press seals it, so two drops in a row are two steps.
    #[test]
    fn a_press_seals_a_change_held_open_by_a_field() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a"]), &none);
        // the search box has the keyboard: no frame settles
        history.observe(&layout(&["a", "b"]), &none, false, false);
        history.observe(&layout(&["a", "b"]), &none, false, false);
        assert_eq!(history.depth(), (0, 0), "held open while the field has the keyboard");
        history.pressed();
        history.observe(&layout(&["a", "b"]), &none, false, false);
        assert_eq!(history.depth(), (1, 0), "sealed by the next press");
        history.observe(&layout(&["a", "b", "c"]), &none, false, false);
        history.pressed();
        history.observe(&layout(&["a", "b", "c"]), &none, false, false);
        assert_eq!(history.depth(), (2, 0));
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(commands(&back.settings), ["a", "b"]);
    }

    #[test]
    fn what_the_next_frame_completes_belongs_to_the_edit() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a", "b"]), &none);
        // Restore defaults, then the frame's start composing what it left
        history.observe(&layout(&[]), &none, true, false);
        history.observe(&layout(&["x", "y"]), &none, true, false);
        history.observe(&layout(&["x", "y"]), &none, true, false);
        assert_eq!(history.depth(), (1, 0), "one step");
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(commands(&back.settings), ["a", "b"]);
        history.observe(&back.settings, &none, true, false);
        let (forward, _) = history.step(EditHistory::Redo).expect("a step");
        assert_eq!(commands(&forward.settings), ["x", "y"], "the composed bars, not the bare ones");
    }

    #[test]
    fn a_change_dropped_where_it_started_leaves_no_step() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a", "b"]), &none);
        history.observe(&layout(&["b", "a"]), &none, false, true);
        edit(&mut history, &layout(&["a", "b"]), &none);
        assert_eq!(history.depth(), (0, 0));
    }

    #[test]
    fn a_new_change_forgets_what_could_be_redone() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a"]), &none);
        edit(&mut history, &layout(&["a", "b"]), &none);
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        edit(&mut history, &back.settings, &none);
        assert_eq!(history.depth(), (0, 1), "the restored layout itself is no change");
        edit(&mut history, &layout(&["a", "c"]), &none);
        assert_eq!(history.depth(), (1, 0));
        assert!(history.step(EditHistory::Redo).is_none());
    }

    #[test]
    fn a_drag_dropped_where_it_started_keeps_what_could_be_redone() {
        let mut history = History::default();
        let settings = layout(&["a"]);
        let at = |x: f32| Places::from([("drawer_1".to_owned(), egui::pos2(x, 40.0))]);
        edit(&mut history, &settings, &at(100.0));
        history.observe(&settings, &at(260.0), false, true);
        edit(&mut history, &settings, &at(260.0));
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        edit(&mut history, &settings, &back.places);
        history.observe(&settings, &at(140.0), false, true);
        history.observe(&settings, &at(100.0), false, true);
        edit(&mut history, &settings, &at(100.0));
        assert_eq!(history.depth(), (0, 1));
        let (forward, _) = history.step(EditHistory::Redo).expect("the redo kept");
        assert_eq!(forward.places, at(260.0));
    }

    #[test]
    fn the_lock_and_hidden_blocks_are_no_step_and_stay_on_undo() {
        use crate::keybinds::{Binding, Input};
        let mut history = History::default();
        let none = Places::new();
        // a block hides only by its shortcut
        let key = super::super::shortcuts::block_key("a");
        let mut first = layout(&["a"]);
        first.shortcuts.insert(
            key.clone(),
            Binding {
                input: Input::Key("KeyH".into()),
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        edit(&mut history, &first, &none);
        let mut locked = first.clone();
        locked.locked = true;
        locked.hidden_blocks.insert(key.clone());
        edit(&mut history, &locked, &none);
        assert_eq!(history.depth(), (0, 0), "the lock is no step");
        let mut edited = locked.clone();
        edited.top = layout(&["a", "b"]).top;
        edit(&mut history, &edited, &none);
        let mut back = history.step(EditHistory::Undo).expect("a step").0.settings;
        carry_live(&mut back, &edited);
        assert_eq!(commands(&back), ["a"]);
        assert!(back.locked, "the lock stays as it is");
        assert!(back.hidden_blocks.contains(&key));
    }

    /// An undo gives a removed Command Search button back and a redo takes
    /// it away again; the one-time migration adds none to either, not even
    /// to a step from before it ran.
    #[test]
    fn undo_and_redo_never_run_the_command_search_migration_again() {
        let none = Places::new();
        let mut settings = Settings::default();
        let bar = |commands: &[&str]| ToolbarSettings {
            buttons: Some(layout(commands).top),
            ..Default::default()
        };
        settings.toolbar = Some(bar(&["search"]));
        let bottom = |settings: &Settings| {
            let buttons = settings.toolbar.as_ref().and_then(|bars| bars.buttons.clone());
            buttons.expect("bars").into_iter().map(|b| b.command).collect::<Vec<_>>()
        };
        let mut history = History::default();
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        let bars = settings.toolbar.as_mut().expect("bars");
        assert!(bars.migrate_command_search_button());
        edit(&mut history, bars, &none);
        let buttons = bars.buttons.as_mut().expect("bottom bar");
        buttons.retain(|b| b.command != "command_search");
        edit(&mut history, bars, &none);
        for (way, expected) in [
            (EditHistory::Undo, &["search", "command_search"][..]),
            (EditHistory::Redo, &["search"][..]),
            (EditHistory::Undo, &["search", "command_search"][..]),
            (EditHistory::Undo, &["search"][..]),
        ] {
            apply(&mut history, &mut settings, way);
            let bars = settings.toolbar.as_mut().expect("bars");
            assert!(!bars.migrate_command_search_button(), "{way:?}");
            assert_eq!(bottom(&settings), expected, "{way:?}");
        }
    }

    #[test]
    fn a_block_hidden_by_its_shortcut_comes_back_hidden() {
        use crate::keybinds::{Binding, Input};
        let mut history = History::default();
        let none = Places::new();
        let key = super::super::shortcuts::block_key("a");
        let mut hidden = layout(&["a", "b"]);
        hidden.shortcuts.insert(
            key.clone(),
            Binding {
                input: Input::Key("KeyH".into()),
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        edit(&mut history, &hidden, &none);
        // hidden by its shortcut: no step
        hidden.hidden_blocks.insert(key.clone());
        edit(&mut history, &hidden, &none);
        assert_eq!(history.depth(), (0, 0));
        // Clear all takes the block, its shortcut and its hiding away
        let cleared = layout(&[]);
        edit(&mut history, &cleared, &none);
        let mut back = history.step(EditHistory::Undo).expect("a step").0.settings;
        carry_live(&mut back, &cleared);
        assert!(back.hidden_blocks.contains(&key), "back hidden");
        // shown again meanwhile with its shortcut kept: it stays shown
        let mut shown = hidden.clone();
        shown.hidden_blocks.clear();
        let mut back = hidden.clone();
        carry_live(&mut back, &shown);
        assert!(back.hidden_blocks.is_empty());
        // hidden while closed, then the shortcut's assignment undone: the
        // block shows, and a shortcut given again later does not hide it
        let mut back = layout(&["a", "b"]);
        carry_live(&mut back, &hidden);
        assert!(back.hidden_blocks.is_empty(), "no shortcut, not hidden");
    }

    #[test]
    fn a_floating_block_hidden_meanwhile_stays_hidden_on_undo() {
        let mut history = History::default();
        let none = Places::new();
        let shown = |shown: bool| {
            let mut settings = layout(&["a"]);
            settings.drawers.insert(
                "drawer_1".into(),
                Drawer {
                    floating: Some(Floating {
                        shown,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
            settings
        };
        edit(&mut history, &shown(true), &none);
        history.closed(&none, false);
        // hidden from its own button, the editor closed
        edit(&mut history, &shown(false), &none);
        // Clear all: no block left to give its latest state
        edit(&mut history, &layout(&[]), &none);
        let mut back = history.step(EditHistory::Undo).expect("a step").0.settings;
        carry_live(&mut back, &layout(&[]));
        let floating = back.drawers["drawer_1"].floating.as_ref().expect("the floating block back");
        assert!(!floating.shown);
    }

    #[test]
    fn a_floating_block_moved_by_hand_is_a_step_and_goes_back() {
        let mut history = History::default();
        let settings = layout(&["a"]);
        let at = |x: f32| Places::from([("drawer_1".to_owned(), egui::pos2(x, 40.0))]);
        edit(&mut history, &settings, &at(100.0));
        edit(&mut history, &settings, &at(100.2));
        assert_eq!(history.depth(), (0, 0), "anchoring's rounding is no move");
        history.observe(&settings, &at(180.0), false, true);
        history.observe(&settings, &at(260.0), false, true);
        edit(&mut history, &settings, &at(260.0));
        assert_eq!(history.depth(), (1, 0));
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(back.places, at(100.0));
    }

    #[test]
    fn a_block_moved_while_the_pointer_holds_something_else_is_no_step() {
        let mut history = History::default();
        let settings = layout(&["a"]);
        let at = |x: f32| Places::from([("drawer_1".to_owned(), egui::pos2(x, 40.0))]);
        edit(&mut history, &settings, &at(100.0));
        // a slider of the interface's scale pressed, held and released
        // while the window moves the block
        for (pressed, down, x) in [(Some(false), true, 100.0), (None, true, 80.0), (None, true, 60.0)] {
            let by_hand = history.in_hand(pressed, down);
            history.observe(&settings, &at(x), false, by_hand);
        }
        assert!(!history.in_hand(None, false));
        edit(&mut history, &settings, &at(60.0));
        assert_eq!(history.depth(), (0, 0));
        // pressed on the block, it is in the hand until the frame after
        // its release
        assert!(history.in_hand(Some(true), true));
        assert!(history.in_hand(None, true));
        assert!(!history.in_hand(None, false));
    }

    #[test]
    fn a_floating_block_moved_by_the_window_is_no_step() {
        let mut history = History::default();
        let settings = layout(&["a"]);
        let at = |x: f32| Places::from([("drawer_1".to_owned(), egui::pos2(x, 40.0))]);
        edit(&mut history, &layout(&[]), &at(100.0));
        edit(&mut history, &settings, &at(100.0));
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        // the viewer's window made smaller: the anchored block follows
        edit(&mut history, &back.settings, &at(60.0));
        assert_eq!(history.depth(), (0, 1), "the redo kept");
        let (forward, _) = history.step(EditHistory::Redo).expect("a step");
        assert_eq!(commands(&forward.settings), ["a"]);
        // closed, the window resized again, reopened: the history stays
        history.closed(&at(60.0), false);
        history.closed(&at(30.0), false);
        edit(&mut history, &forward.settings, &at(30.0));
        assert_eq!(history.depth(), (1, 0));
        // undoing the other change leaves the block where the window put it
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert!(commands(&back.settings).is_empty());
        assert_eq!(back.places, at(30.0));
    }

    #[test]
    fn a_block_moved_by_hand_and_then_by_the_window_goes_back_by_hand_only() {
        let mut history = History::default();
        let at = |x: f32| Places::from([("drawer_1".to_owned(), egui::pos2(x, 40.0))]);
        edit(&mut history, &layout(&["a"]), &at(100.0));
        // dragged to 200, then the window moves it to 180
        history.observe(&layout(&["a"]), &at(200.0), false, true);
        edit(&mut history, &layout(&["a"]), &at(200.0));
        edit(&mut history, &layout(&["a"]), &at(180.0));
        assert_eq!(history.depth(), (1, 0));
        let (back, _) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(back.places, at(100.0), "where the hand took it from");
    }

    #[test]
    fn the_history_survives_reopening_unless_the_layout_changed_meanwhile() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a"]), &none);
        edit(&mut history, &layout(&["a", "b"]), &none);
        history.closed(&none, false);
        edit(&mut history, &layout(&["a", "b"]), &none);
        assert_eq!(history.depth(), (1, 0), "reopened on the same layout");
        history.closed(&none, false);
        // an interface loaded from its block, the editor closed
        edit(&mut history, &layout(&["x"]), &none);
        assert_eq!(history.depth(), (0, 0));
        assert!(history.step(EditHistory::Undo).is_none());
        // a floating block dragged, the editor closed
        let at = |x: f32| Places::from([("drawer_1".to_owned(), egui::pos2(x, 40.0))]);
        edit(&mut history, &layout(&["x", "y"]), &at(100.0));
        assert_eq!(history.depth(), (1, 0));
        history.closed(&at(100.0), false);
        history.closed(&at(300.0), true);
        edit(&mut history, &layout(&["x", "y"]), &at(300.0));
        assert_eq!(history.depth(), (0, 0));
    }

    #[test]
    fn closing_the_editor_keeps_the_change_under_way() {
        let mut history = History::default();
        let none = Places::new();
        edit(&mut history, &layout(&["a"]), &none);
        history.observe(&layout(&["a", "b"]), &none, false, true);
        history.closed(&none, false);
        assert_eq!(history.depth(), (1, 0));
    }

    #[test]
    fn the_history_keeps_its_depth() {
        let mut history = History::default();
        let none = Places::new();
        let names: Vec<String> = (0..DEPTH + 20).map(|i| format!("c{i}")).collect();
        for i in 0..names.len() {
            let current: Vec<&str> = names[..=i].iter().map(String::as_str).collect();
            edit(&mut history, &layout(&current), &none);
        }
        assert_eq!(history.depth(), (DEPTH, 0));
        let mut oldest = None;
        while let Some((step, _)) = history.step(EditHistory::Undo) {
            oldest = Some(step);
        }
        assert_eq!(oldest.expect("steps").settings.top.len(), names.len() - DEPTH);
    }

    /// Takes an undo or redo as `track_history` and the app do.
    fn apply(history: &mut History, settings: &mut Settings, way: EditHistory) {
        let (target, load) = history.step(way).expect("a step");
        let mut restored = target.settings;
        carry_live(&mut restored, settings.toolbar.as_ref().expect("bars"));
        settings.toolbar = Some(restored);
        if let Some(load) = load {
            let again = load.take_back(settings);
            history.taken_back(again);
        }
    }

    #[test]
    fn an_interface_loaded_goes_back_and_forth_with_its_look() {
        let skin = Layout::default();
        let none = Places::new();
        let mut settings = Settings::default();
        Preset::Light.apply(&mut settings, &skin);
        let mut history = History::default();
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        let aurora = settings.clone();
        Preset::Legacy.apply(&mut settings, &skin);
        history.loaded(Load::new(&aurora, &settings));
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        assert_eq!(history.depth(), (1, 0));
        let legacy = settings.clone();
        assert!(legacy.classic_bars && !aurora.classic_bars);
        apply(&mut history, &mut settings, EditHistory::Undo);
        assert_eq!(json(&settings), json(&aurora), "the bars, the look and the chosen interface back");
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        apply(&mut history, &mut settings, EditHistory::Redo);
        assert_eq!(json(&settings), json(&legacy));
    }

    #[test]
    fn an_interface_loaded_with_the_same_bars_is_still_a_step() {
        let none = Places::new();
        let mut settings = Settings {
            toolbar: Some(layout(&["a"])),
            ..Default::default()
        };
        let mut history = History::default();
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        let was = settings.clone();
        // a personal interface of the same buttons on the Legacy base
        settings.classic_bars = !settings.classic_bars;
        history.loaded(Load::new(&was, &settings));
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        assert_eq!(history.depth(), (1, 0));
        apply(&mut history, &mut settings, EditHistory::Undo);
        assert_eq!(settings.classic_bars, was.classic_bars);
    }

    /// The thumbnails the app sets when the Conversations button leaves the
    /// bars (or comes back) go with that edit, noted after it on its frame:
    /// its undo puts back the choice made in Preferences, not one from the
    /// placement.
    #[test]
    fn the_thumbnails_a_button_edit_set_come_back_with_its_undo() {
        use crate::settings::ChatThumbnails;
        let none = Places::new();
        let mut settings = Settings {
            chat_thumbnails: ChatThumbnails::ChatBar,
            ..Default::default()
        };
        let mut history = History::default();
        edit(&mut history, &layout(&["a", "conversations"]), &none);
        // the button dropped out of the bars: its frame, released
        history.observe(&layout(&["a"]), &none, false, false);
        let was = settings.clone();
        settings.chat_thumbnails = ChatThumbnails::Off;
        history.wrote(Load::new(&was, &settings));
        history.observe(&layout(&["a"]), &none, true, false);
        assert_eq!(history.depth(), (1, 0));
        let (back, load) = history.step(EditHistory::Undo).expect("a step");
        assert_eq!(commands(&back.settings), ["a", "conversations"]);
        let again = load.expect("undone as a load").take_back(&mut settings);
        assert_eq!(settings.chat_thumbnails, ChatThumbnails::ChatBar);
        history.taken_back(again);
        let (_, load) = history.step(EditHistory::Redo).expect("a step");
        load.expect("redone as a load").take_back(&mut settings);
        assert_eq!(settings.chat_thumbnails, ChatThumbnails::Off);
    }

    /// An interface loaded while a change is under way (a name still being
    /// typed, the interface clicked at once) is a step of its own: its undo
    /// leaves the change.
    #[test]
    fn an_interface_loaded_during_a_change_is_a_step_of_its_own() {
        let none = Places::new();
        let settings = Settings::default();
        let mut history = History::default();
        edit(&mut history, &layout(&["a"]), &none);
        // renamed, the field still with the keyboard: nothing settled
        history.observe(&layout(&["b"]), &none, false, false);
        history.loaded(Load::new(&settings, &settings));
        // the load's bars, composed at the next frame
        edit(&mut history, &layout(&["c"]), &none);
        assert_eq!(history.depth(), (2, 0));
        let (back, load) = history.step(EditHistory::Undo).expect("the load");
        assert_eq!(commands(&back.settings), ["b"], "the rename kept");
        assert!(load.is_some(), "undone as a load");
        let (back, load) = history.step(EditHistory::Undo).expect("the rename");
        assert_eq!(commands(&back.settings), ["a"]);
        assert!(load.is_none());
    }

    #[test]
    fn an_interface_loaded_that_writes_only_bars_is_still_a_load() {
        let none = Places::new();
        let settings = Settings::default();
        let mut history = History::default();
        edit(&mut history, &layout(&["a"]), &none);
        // the same interface again, its preferences already as it sets them
        history.loaded(Load::new(&settings, &settings));
        edit(&mut history, &layout(&["a", "conversations"]), &none);
        let (_, load) = history.step(EditHistory::Undo).expect("a step");
        assert!(load.is_some(), "undone as a load");
        // loaded with nothing changed at all: no step
        let mut history = History::default();
        edit(&mut history, &layout(&["a"]), &none);
        history.loaded(Load::new(&settings, &settings));
        edit(&mut history, &layout(&["a"]), &none);
        assert_eq!(history.depth(), (0, 0));
    }

    #[test]
    fn a_preference_the_undo_left_is_left_by_the_redo_too() {
        let skin = Layout::default();
        let none = Places::new();
        let mut settings = Settings::default();
        Preset::Light.apply(&mut settings, &skin);
        let mut history = History::default();
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        let aurora = settings.clone();
        Preset::Legacy.apply(&mut settings, &skin);
        assert_ne!(settings.classic_search, aurora.classic_search, "the load changes the search");
        history.loaded(Load::new(&aurora, &settings));
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        // Preferences: the search put back as it was before the load
        settings.classic_search = aurora.classic_search;
        apply(&mut history, &mut settings, EditHistory::Undo);
        assert_eq!(settings.classic_bars, aurora.classic_bars, "the load undone");
        assert_eq!(settings.classic_search, aurora.classic_search);
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        apply(&mut history, &mut settings, EditHistory::Redo);
        assert!(settings.classic_bars, "the load redone");
        assert_eq!(settings.classic_search, aurora.classic_search, "the search the undo left stays");
    }

    #[test]
    fn an_interface_loaded_with_the_editor_closed_starts_the_history_again() {
        let none = Places::new();
        let mut settings = Settings {
            toolbar: Some(layout(&["a"])),
            ..Default::default()
        };
        let mut history = History::default();
        edit(&mut history, &layout(&[]), &none);
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        history.closed(&none, false);
        // the same interface loaded again: nothing changes, the history stays
        history.loaded(Load::new(&settings, &settings));
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        assert_eq!(history.depth(), (1, 0));
        history.closed(&none, false);
        // a personal interface of the same buttons on the other base
        let was = settings.clone();
        settings.classic_bars = !settings.classic_bars;
        history.loaded(Load::new(&was, &settings));
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        assert_eq!(history.depth(), (0, 0));
    }

    #[test]
    fn a_preference_changed_since_the_load_stays() {
        let skin = Layout::default();
        let mut settings = Settings::default();
        Preset::Light.apply(&mut settings, &skin);
        let was = settings.clone();
        Preset::Legacy.apply(&mut settings, &skin);
        let load = Load::new(&was, &settings);
        // Preferences › Aurora: the Aurora chat chosen again by hand
        settings.chat_style = was.chat_style;
        settings.classic_search = !settings.classic_search;
        let chosen = settings.classic_search;
        load.take_back(&mut settings);
        assert_eq!(settings.classic_search, chosen);
        assert_eq!(settings.classic_bars, was.classic_bars);
    }

    #[test]
    fn a_load_takes_back_every_preference_it_wrote() {
        let skin = Layout::default();
        for (from, to) in [(Preset::Light, Preset::Legacy), (Preset::Legacy, Preset::Light)] {
            let mut settings = Settings::default();
            from.apply(&mut settings, &skin);
            let was = settings.clone();
            to.apply(&mut settings, &skin);
            Load::new(&was, &settings).take_back(&mut settings);
            settings.toolbar = was.toolbar.clone();
            assert_eq!(json(&settings), json(&was), "{to:?} over {from:?}");
        }
        for (from, to) in [
            (crate::ui::options::Look::Aurora, crate::ui::options::Look::Legacy),
            (crate::ui::options::Look::Legacy, crate::ui::options::Look::Aurora),
        ] {
            let mut settings = Settings::default();
            crate::ui::options::set_look(&mut settings, from);
            let was = settings.clone();
            crate::ui::options::set_look(&mut settings, to);
            Load::new(&was, &settings).take_back(&mut settings);
            assert_eq!(json(&settings), json(&was), "{to:?} over {from:?}");
        }
        // the notice's offer over bars from before the interfaces, on the
        // Legacy base, then "Previous interface" (`notice`)
        let mut settings = Settings {
            toolbar: Some(layout(&["a"])),
            classic_bars: true,
            ..Default::default()
        };
        let was = settings.clone();
        notice::answer(&mut settings, &skin, notice::Answer::Try);
        let tried = settings.clone();
        Load::new(&was, &settings).take_back(&mut settings);
        settings.toolbar = was.toolbar.clone();
        assert!(settings.interface_notice_seen, "the notice stays answered");
        settings.interface_notice_seen = was.interface_notice_seen;
        assert_eq!(json(&settings), json(&was), "the notice's offer");
        let mut settings = tried.clone();
        assert!(notice::restore(&mut settings));
        Load::new(&tried, &settings).take_back(&mut settings);
        settings.toolbar = tried.toolbar.clone();
        assert_eq!(json(&settings), json(&tried), "\"Previous interface\"");
    }

    /// "Previous interface" pressed while editing, recorded as
    /// `App::interface_notice` does, is an interface loaded: its undo puts
    /// back the Aurora interface with its base, its name and the kept bars
    /// (the button is there again), and its redo the bars kept.
    #[test]
    fn previous_interface_is_undone_and_redone_as_a_load() {
        let skin = Layout::default();
        let none = Places::new();
        let mut settings = Settings {
            toolbar: Some(layout(&["a"])),
            classic_bars: true,
            ..Default::default()
        };
        notice::answer(&mut settings, &skin, notice::Answer::Try);
        let mut history = History::default();
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        let tried = settings.clone();
        assert!(!tried.classic_bars && tried.toolbar_selection.is_some() && tried.toolbar_previous.is_some());
        assert!(notice::restore(&mut settings));
        history.loaded(Load::new(&tried, &settings));
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        assert_eq!(history.depth(), (1, 0));
        let previous = settings.clone();
        assert!(previous.classic_bars && previous.toolbar_selection.is_none() && previous.toolbar_previous.is_none());
        apply(&mut history, &mut settings, EditHistory::Undo);
        assert!(!settings.classic_bars, "the Aurora interface's base");
        assert_eq!(settings.toolbar_selection, tried.toolbar_selection, "its name");
        assert_eq!(settings.toolbar_previous, tried.toolbar_previous, "the kept bars");
        let bars = |settings: &Settings| layout_only(settings.toolbar.as_ref().expect("bars"));
        assert_eq!(bars(&settings), bars(&tried));
        edit(&mut history, settings.toolbar.as_ref().expect("bars"), &none);
        apply(&mut history, &mut settings, EditHistory::Redo);
        assert!(settings.classic_bars && settings.toolbar_selection.is_none() && settings.toolbar_previous.is_none());
        assert_eq!(bars(&settings), bars(&previous));
    }

    /// Ctrl+Z belongs to the window with a history of its own in front of
    /// the editor: Build › Land alone (Aurora style) in front keeps terrain
    /// undo; the editor in front takes it.
    #[test]
    fn ctrl_z_is_the_land_tool_s_while_it_is_in_front_of_the_editor() {
        let land = crate::build::ui::TOOL_WINDOWS[3];
        let editor = super::super::editor::WINDOW;
        for (front, expected) in [(land, None), (editor, Some(EditHistory::Undo))] {
            let ctx = egui::Context::default();
            let toolbar = ToolbarUi::default();
            let mut seen = None;
            for frame in 0..3 {
                let events = if frame == 2 {
                    vec![egui::Event::Key {
                        key: egui::Key::Z,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::COMMAND,
                    }]
                } else {
                    Vec::new()
                };
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    events,
                    ..Default::default()
                };
                let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    for (window, x) in [(editor, 10.0), (land, 300.0)] {
                        egui::Area::new(egui::Id::unique(window))
                            .fixed_pos(egui::pos2(x, 10.0))
                            .show(ui.ctx(), |ui| ui.label(window));
                    }
                    ui.ctx()
                        .move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique(front)));
                    if frame == 2 {
                        seen = toolbar.history_key(ui.ctx()).map(|(request, _)| request);
                    }
                }));
            }
            assert_eq!(seen, expected, "{front} in front");
        }
    }

    /// An undo or redo taken by the editor takes every other one pressed in
    /// the same frame with it: none reaches the build tools behind.
    #[test]
    fn a_step_by_key_takes_every_history_key_of_the_frame() {
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![
                key(egui::Key::Y, egui::Modifiers::COMMAND),
                key(egui::Key::Z, egui::Modifiers::COMMAND),
                key(egui::Key::Z, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT),
                key(egui::Key::Z, egui::Modifiers::NONE),
                key(egui::Key::Delete, egui::Modifiers::NONE),
            ],
            ..Default::default()
        };
        let mut left = Vec::new();
        let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
            consume_history_keys(ui.ctx());
            left = ui.ctx().input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match *e {
                        egui::Event::Key { key, modifiers, .. } => Some((key, modifiers)),
                        _ => None,
                    })
                    .collect()
            });
        }));
        assert_eq!(
            left,
            vec![(egui::Key::Z, egui::Modifiers::NONE), (egui::Key::Delete, egui::Modifiers::NONE)]
        );
    }

    /// A press seals a step only when no other button is held: a right
    /// click in the middle of a drag leaves the drag one step.
    #[test]
    fn only_a_press_with_no_button_held_is_fresh() {
        let at = egui::pos2(10.0, 10.0);
        let button = |button, pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let ctx = egui::Context::default();
        let mut fresh = Vec::new();
        for events in [
            vec![egui::Event::PointerMoved(at), button(egui::PointerButton::Primary, true)],
            vec![],
            vec![button(egui::PointerButton::Secondary, true)],
            vec![
                button(egui::PointerButton::Secondary, false),
                button(egui::PointerButton::Primary, false),
            ],
            vec![button(egui::PointerButton::Secondary, true)],
        ] {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| fresh.push(ui.ctx().input(|i| fresh_press(&i.pointer)))));
        }
        assert_eq!(fresh, vec![true, false, false, false, true]);
    }

    /// Popped out, the editor leaves Ctrl+Z alone while a dialog waits in
    /// the viewer's window (an interface's Save or Delete).
    #[test]
    fn the_popped_out_editor_waits_for_a_dialog_in_the_viewer_s_window() {
        for (viewer_modal, expected) in [(true, None), (false, Some(EditHistory::Undo))] {
            let ctx = egui::Context::default();
            let toolbar = ToolbarUi::default();
            let mut seen = None;
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Z,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
                ..Default::default()
            };
            let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| seen = toolbar.outside_key(ui.ctx(), viewer_modal)));
            assert_eq!(seen, expected, "dialog: {viewer_modal}");
        }
    }

    /// Undo or redo pressed in the editor popped out is its own: the
    /// animation timeline, the Director or the build tools behind it, which
    /// the viewer's handling would also hand it to, keep theirs. The window
    /// the press came from decides.
    #[test]
    fn the_popped_out_editor_keeps_its_undo_from_the_viewer() {
        use crate::keybinds::Mods;
        let mut toolbar = ToolbarUi {
            open: true,
            ..Default::default()
        };
        let editor = crate::outside::viewport(egui::Id::unique(super::super::editor::WINDOW));
        let ctrl = Mods {
            ctrl: true,
            ..Default::default()
        };
        let shift = Mods { shift: true, ..ctrl };
        assert!(toolbar.keeps_outside_key(editor, egui::Key::Z, ctrl));
        assert!(toolbar.keeps_outside_key(editor, egui::Key::Y, ctrl));
        assert!(toolbar.keeps_outside_key(editor, egui::Key::Z, shift));
        assert!(
            !toolbar.keeps_outside_key(editor, egui::Key::Delete, Mods::default()),
            "not a history key"
        );
        let director = crate::outside::viewport(egui::Id::unique(crate::ui::director::WINDOW));
        assert!(
            !toolbar.keeps_outside_key(director, egui::Key::Z, ctrl),
            "from another window outside"
        );
        toolbar.open = false;
        assert!(!toolbar.keeps_outside_key(editor, egui::Key::Z, ctrl), "the editor closed");
    }
}
