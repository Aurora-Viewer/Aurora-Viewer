// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloaterreg.cpp, llui/llfloaterreg.h, newview/llpreviewanim.cpp,
//   newview/llpreviewanim.h, newview/llpreviewnotecard.cpp,
//   newview/llpreviewnotecard.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLPreviewNotecard document lifecycle (Firestorm, originally LGPL 2.1).
//! Keep the draft until its own upload is acknowledged, including on close.

use super::*;
use aurora_net::inventory::notecard::Notecard;

pub(super) struct Description {
    pub item: Uuid,
    pub original: String,
    pub text: String,
}

pub fn document_demo_events(ctx: &egui::Context, frame: u64, st: &mut InventoryUi) -> Vec<egui::Event> {
    let Ok(mode) = std::env::var("AURORA_DEMO_INVENTORY") else {
        return Vec::new();
    };
    if matches!(
        mode.as_str(),
        "note-markdown"
            | "note-source"
            | "note-classic"
            | "note-format"
            | "note-remember"
            | "note-lsl"
            | "note-lsl-markdown"
            | "note-find"
            | "note-replace"
    ) {
        if frame < 600 && mode != "note-remember" {
            st.notecard_view = Some(match mode.as_str() {
                "note-markdown" | "note-lsl-markdown" => super::markdown::View::Markdown,
                "note-source" | "note-format" | "note-lsl" => super::markdown::View::Edit,
                _ => super::markdown::View::Classic,
            });
        }
        if frame == 610
            && let Some(item) = st.preview
        {
            // Saved auxiliary panels can overlap the scenario's document.
            ctx.move_to_top(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique(preview_window_id(st.ui_id, item, 7)),
            ));
        }
        if mode == "note-format"
            && let Some(item) = st.preview
        {
            let id = egui::Id::unique(("inventory_document_text", st.ui_id, item));
            if frame == 650
                && let Some(Ok(text)) = &st.preview_text
                && let Some(start) = text.find("- ").map(|at| at + 2)
            {
                let end = text[start..].find(char::is_whitespace).map_or(text.len(), |at| start + at);
                let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(text[..start].chars().count()),
                    egui::text::CCursor::new(text[..end].chars().count()),
                )));
                state.store(ctx, id);
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
            let button = match frame {
                670 | 671 => Some("demo_format_bold"),
                710 | 711 => Some("demo_format_help"),
                _ => None,
            };
            if let Some(rect) = button.and_then(|key| ctx.data_mut(|data| data.get_temp::<egui::Rect>(id.with(key)))) {
                return vec![
                    egui::Event::PointerMoved(rect.center()),
                    egui::Event::PointerButton {
                        pos: rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: matches!(frame, 670 | 710),
                        modifiers: egui::Modifiers::NONE,
                    },
                ];
            }
        }
        // note-find: the find bar opens at frame 650 on "female" and goes to
        // its first match; note-replace then replaces all of them at 690
        if matches!(mode.as_str(), "note-find" | "note-replace")
            && let Some(item) = st.preview
            && let Some(Ok(text)) = &mut st.preview_text
        {
            let id = egui::Id::unique(("inventory_document_text", st.ui_id, item));
            let mut changed = false;
            if frame == 650 {
                st.notecard_find.begin(ctx, id, text);
                st.notecard_find.demo_texts("female", "woman");
                st.notecard_find.find(ctx, id, text);
            }
            if frame == 690 && mode == "note-replace" {
                changed = st.notecard_find.replace_all(ctx, id, text);
            }
            if changed {
                st.document_changed();
            }
        }
        return Vec::new();
    }
    if !matches!(
        mode.as_str(),
        "note-edit"
            | "note-save"
            | "note-close"
            | "note-error"
            | "note-embedded"
            | "note-task-save"
            | "note-task-error"
            | "note-drop"
            | "note-image"
            | "note-landmark"
            | "note-copy"
            | "note-menu-right"
            | "note-rez"
    ) {
        return Vec::new();
    }
    let Some(item) = st.preview else { return Vec::new() };
    let editor = egui::Id::unique(("inventory_document_text", st.ui_id, item));
    // note-rez: the embedded object dragged out of the text from frame 650,
    // released over the world at frame 680 (RezObjectFromNotecard)
    if mode == "note-rez" {
        let Some(rect) = ctx.data_mut(|data| data.get_temp::<egui::Rect>(editor.with(("demo_attachment", '\u{100002}')))) else {
            return Vec::new();
        };
        let start = rect.center();
        let screen = ctx.content_rect();
        let target = egui::pos2(screen.right() - screen.width() * 0.12, screen.bottom() - screen.height() * 0.3);
        let pos = match frame {
            650 => start,
            651..=679 => start + (target - start) * ((frame - 650) as f32 / 30.0),
            680 => target,
            _ => return Vec::new(),
        };
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if matches!(frame, 650 | 680) {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: frame == 650,
                modifiers: Default::default(),
            });
        }
        return events;
    }
    if mode == "note-drop" {
        let Some(rect) = ctx.data_mut(|data| data.get_temp::<egui::Rect>(editor.with("demo_rect"))) else {
            return Vec::new();
        };
        let pos = rect.min + egui::vec2(24.0, 12.0);
        if frame == 650 {
            egui::DragAndDrop::set_payload(ctx, InvDrag(Uuid::from_u128(8104)));
        }
        if matches!(frame, 650 | 651) {
            return vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 650,
                    modifiers: Default::default(),
                },
            ];
        }
        if frame == 670 {
            ctx.memory_mut(|m| m.request_focus(editor));
        }
    }
    if matches!(mode.as_str(), "note-image" | "note-landmark" | "note-copy" | "note-menu-right") {
        if mode == "note-copy"
            && matches!(frame, 670 | 671)
            && let Some(rect) = ctx.data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("notecard_copy_confirm", st.ui_id))))
        {
            return vec![
                egui::Event::PointerMoved(rect.center()),
                egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: frame == 670,
                    modifiers: Default::default(),
                },
            ];
        }
        let marker = if matches!(mode.as_str(), "note-image" | "note-menu-right") {
            '\u{100000}'
        } else if mode == "note-landmark" {
            '\u{100001}'
        } else {
            '\u{100002}'
        };
        if !matches!(frame, 650 | 651) {
            return Vec::new();
        }
        let Some(rect) = ctx.data_mut(|data| data.get_temp::<egui::Rect>(editor.with(("demo_attachment", marker)))) else {
            return Vec::new();
        };
        let pos = rect.center();
        return vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: if mode == "note-menu-right" {
                    egui::PointerButton::Secondary
                } else {
                    egui::PointerButton::Primary
                },
                pressed: frame.is_multiple_of(2),
                modifiers: Default::default(),
            },
        ];
    }
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        },
    };
    if frame == 650 && mode != "note-drop" {
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("inventory_document_text", st.ui_id, item))));
        return vec![
            key(egui::Key::End),
            egui::Event::Text(aurora_i18n::tr!("notecard-demo-edit").into()),
        ];
    }
    if frame == 670
        && matches!(
            mode.as_str(),
            "note-save" | "note-error" | "note-task-save" | "note-task-error" | "note-drop"
        )
    {
        return vec![key(egui::Key::S)];
    }
    if frame == 670 && mode == "note-close" {
        st.dialog = Some(EditDialog::Discard(item));
    }
    Vec::new()
}

/// Properties asked for in a folder or additional window
/// (`InventoryUi::properties_asked`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PropertiesAsk {
    One(Uuid),
    Many(Vec<Uuid>),
}

impl InventoryUi {
    /// LLAnimationBridge::performAction / LLPreviewAnim::play: playback uses
    /// the existing preview, or opens one for a context-menu action.
    pub fn open_animation(&mut self, ctx: &egui::Context, inv: &Inventory, asset: Uuid) {
        let matches = |item: &aurora_net::inventory::InvItem| item.asset_type == 20 && item.asset_id == asset;
        let item = std::iter::once(&*self)
            .chain(self.windows.iter().map(|w| &*w.state))
            .filter_map(|state| state.preview.and_then(|id| inv.items.get(&id)))
            .find(|item| matches(item))
            .or_else(|| inv.items.values().find(|item| matches(item)))
            .map(|item| item.id);
        if let Some(item) = item {
            self.open_document(ctx, item, 20, None);
        }
    }

    /// LLFloaterReg::showInstance: each item owns its document. Opening an
    /// existing item raises/restores it without replacing an unsaved draft.
    pub fn open_document(&mut self, ctx: &egui::Context, item: Uuid, kind: i32, owner: Option<egui::Id>) -> bool {
        let existing = if self.preview == Some(item) {
            self.document_owner = owner;
            Some((self.ui_id, self.preview_text.is_none()))
        } else {
            self.windows.iter_mut().find(|w| w.state.preview == Some(item)).map(|w| {
                w.state.document_owner = owner;
                (w.state.ui_id, w.state.preview_text.is_none())
            })
        };
        if let Some((editor, loading)) = existing {
            // Reopening an existing document should activate it too, even if
            // another application field currently holds keyboard focus.
            if kind == 7 {
                if self.ui_id == editor {
                    self.notecard_focus_pending = true;
                } else if let Some(window) = self.windows.iter_mut().find(|w| w.state.ui_id == editor) {
                    window.state.notecard_focus_pending = true;
                }
            }
            let id = self
                .tab_hosts
                .focus(editor)
                .unwrap_or_else(|| preview_window_id(editor, item, kind));
            super::super::widgets::bring_floater_front(ctx, &id);
            ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique(id)));
            return loading;
        }
        let mut state = Self::document(item);
        state.document_owner = owner;
        self.windows.push(InventoryWindow {
            id: state.ui_id,
            root: Uuid::nil(),
            additional: false,
            state: Box::new(state),
            open: false,
        });
        true
    }

    pub fn open_properties_many(&mut self, ids: &[Uuid]) {
        let mut members = Vec::new();
        for id in ids {
            if !self
                .windows
                .iter()
                .any(|w| matches!(w.state.dialog, Some(EditDialog::Properties(item)) if item == *id))
            {
                let mut state = Self {
                    ui_id: Uuid::new_v4(),
                    dialog: Some(EditDialog::Properties(*id)),
                    ..Default::default()
                };
                if matches!(self.dialog, Some(EditDialog::Properties(item)) if item == *id) {
                    self.dialog = None;
                    state.property_edit = self.property_edit.take();
                }
                self.windows.push(InventoryWindow {
                    id: state.ui_id,
                    root: Uuid::nil(),
                    additional: false,
                    state: Box::new(state),
                    open: false,
                });
            }
            if let Some(window) = self
                .windows
                .iter()
                .find(|w| matches!(w.state.dialog, Some(EditDialog::Properties(item)) if item == *id))
            {
                members.push(window.id);
            }
        }
        self.tab_hosts.group("inventory_properties", members);
    }

    /// A folder or additional window's Properties request, on the main
    /// inventory's state: an item already shown comes to the front (its
    /// tab selected), the others open in windows of their own, grouped
    /// when several were asked at once.
    pub(super) fn answer_properties(&mut self, ctx: &egui::Context, ask: PropertiesAsk) {
        match ask {
            PropertiesAsk::Many(ids) => self.open_properties_many(&ids),
            PropertiesAsk::One(id) => {
                if !self.focus_properties(ctx, id) {
                    self.open_properties_many(&[id]);
                    self.focus_properties(ctx, id);
                }
            }
        }
    }

    pub fn focus_properties(&mut self, ctx: &egui::Context, item: Uuid) -> bool {
        let Some(window) = self
            .windows
            .iter()
            .find(|w| matches!(w.state.dialog, Some(EditDialog::Properties(id)) if id == item))
        else {
            return false;
        };
        let id = window.id;
        let host = self.tab_hosts.focus(id).unwrap_or_else(|| format!("inventory_properties_{id}"));
        widgets::open_floater(ctx, &host, &mut true);
        // (a window taken out of the viewer's is raised too)
        widgets::bring_floater_front(ctx, &host);
        true
    }

    /// Groups the open documents of `items`. Those just opened from the dual
    /// layout's right pane are still in `dual`'s list: they join this one's
    /// before the next frame draws them, where the group finds them.
    pub fn group_documents(&mut self, items: &[Uuid], dual: Option<&Self>) {
        let windows = items
            .iter()
            .filter_map(|id| {
                self.windows
                    .iter()
                    .chain(dual.into_iter().flat_map(|dual| dual.windows.iter()))
                    .find(|w| w.state.preview == Some(*id))
                    .map(|w| w.id)
            })
            .collect();
        self.tab_hosts.group("inventory_documents", windows);
    }

    pub fn document(item: Uuid) -> Self {
        Self {
            ui_id: Uuid::new_v4(),
            preview: Some(item),
            ..Default::default()
        }
    }

    pub fn reset_document(&mut self) {
        self.preview_text = None;
        self.preview_can_edit = false;
        self.preview_source = None;
        self.notecard_view = Default::default();
        self.notecard_focus_pending = false;
        self.notecard_markdown = Default::default();
        self.notecard_find.hide();
        self.attachment_preview = None;
        self.preview_original.clear();
        self.preview_description = None;
        self.preview_message.clear();
        self.preview_dirty = false;
        self.save_pending = false;
        self.content_save = None;
        self.close_after_save = false;
    }

    pub fn load_document(&mut self, kind: i32, can_edit: bool, result: &Result<Vec<u8>, String>) {
        // A late download (another window or a refresh) must not erase a draft.
        if self.preview_dirty || self.save_pending {
            return;
        }
        if self.preview_text.as_ref().is_some_and(Result::is_ok)
            && let Err(reason) = result
        {
            self.preview_message.clone_from(reason);
            return;
        }
        // A newly loaded document is ready to take focus on its first
        // interactive frame, not while an egui floater is sizing itself.
        let was_loaded = self.preview_text.as_ref().is_some_and(Result::is_ok);
        self.preview_source = None;
        self.preview_can_edit = false;
        let result = result.as_ref().map_err(Clone::clone).and_then(|data| {
            if kind == 7 {
                let note = Notecard::decode(data)?;
                let text = note.text.clone();
                self.preview_source = Some(note);
                self.preview_can_edit = can_edit;
                Ok(text)
            } else {
                let (text, editable) = crate::world::inventory::preview::text(kind, data)?;
                self.preview_can_edit = can_edit && editable;
                Ok(text)
            }
        });
        if let Ok(text) = &result {
            self.preview_original.clone_from(text);
        }
        if kind == 7 && result.is_ok() && !was_loaded {
            self.notecard_focus_pending = true;
        }
        self.preview_text = Some(result);
    }

    pub fn document_changed(&mut self) {
        self.preview_dirty = self
            .preview_text
            .as_ref()
            .is_some_and(|r| r.as_ref().is_ok_and(|t| t != &self.preview_original));
        self.preview_message.clear();
    }

    pub fn start_content_save(&mut self, request: Uuid, kind: i32, text: String, close: bool) -> Result<Vec<u8>, String> {
        if self.save_pending
            || !self.preview_can_edit
            || !self.preview_dirty
            || self.preview_text.as_ref().and_then(|r| r.as_ref().ok()) != Some(&text)
        {
            return Err(aurora_i18n::tr!("notecard-edit-denied").into());
        }
        let data = if kind == 7 {
            self.preview_source
                .as_ref()
                .ok_or_else(|| aurora_i18n::tr!("world-inventory-preview-invalid-notecard").to_owned())?
                .encode(&text)?
        } else {
            text.as_bytes().to_vec()
        };
        self.content_save = Some((request, data.clone(), text));
        self.save_pending = true;
        self.close_after_save = close;
        self.preview_message.clear();
        Ok(data)
    }

    pub fn finish_content_save(&mut self, request: Uuid, error: Option<&str>) -> bool {
        if self.content_save.as_ref().is_none_or(|(id, _, _)| *id != request) {
            return false;
        }
        let Some((_, data, saved_text)) = self.content_save.take() else {
            return false;
        };
        self.save_pending = false;
        if let Some(reason) = error {
            self.close_after_save = false;
            // its group is looked up at the next draw: this window may have
            // joined another one since `tab_host` was taken
            self.tab_save_failed = true;
            self.preview_message = aurora_i18n::tr!("notecard-save-failed", reason = reason);
            return true;
        }
        self.preview_original.clone_from(&saved_text);
        self.document_changed();
        if !self.preview_dirty
            && self.preview_source.is_some()
            && let Ok(note) = Notecard::decode(&data)
        {
            self.preview_original.clone_from(&note.text);
            self.preview_text = Some(Ok(note.text.clone()));
            self.preview_source = Some(note);
        }
        self.preview_message = aurora_i18n::tr!("app-document-saved").into();
        if self.close_after_save && !self.preview_dirty {
            self.preview = None;
            self.reset_document();
            self.dialog = None;
        }
        self.close_after_save = false;
        true
    }
}

pub(super) fn preview_window_id(editor: Uuid, item: Uuid, kind: i32) -> String {
    format!(
        "{}_{}_{}",
        if kind == 7 { "notecard_preview" } else { "inventory_preview" },
        editor,
        item
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_playback_reuses_its_window_and_preserves_another_document() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        let asset = Uuid::from_u128(10);
        let items = [Uuid::from_u128(2), Uuid::from_u128(3)];
        inv.add_items(
            items
                .map(|id| aurora_net::inventory::InvItem {
                    id,
                    asset_id: asset,
                    asset_type: 20,
                    ..Default::default()
                })
                .to_vec(),
        );
        for item in items {
            let mut state = draft("Unsaved note");
            state.open_document(&ctx, item, 20, None);
            let editor = state.windows[0].id;
            state.windows[0].state.animation_description = Some((item, "Edited description".into()));
            for _ in 0..3 {
                state.open_animation(&ctx, &inv, asset);
                assert_eq!(state.windows.len(), 1);
                assert_eq!(state.windows[0].id, editor);
                assert_eq!(state.windows[0].state.preview, Some(item));
                assert_eq!(
                    state.windows[0].state.animation_description,
                    Some((item, "Edited description".into()))
                );
                assert_eq!(state.preview, Some(Uuid::from_u128(1)));
                assert_eq!(state.preview_text, Some(Ok("Unsaved note".into())));
                assert!(state.preview_dirty);
            }
        }
    }

    #[test]
    fn animation_menu_playback_opens_once_and_reuses_a_main_preview() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        let item = Uuid::from_u128(2);
        let asset = Uuid::from_u128(10);
        inv.add_items(vec![aurora_net::inventory::InvItem {
            id: item,
            asset_id: asset,
            asset_type: 20,
            ..Default::default()
        }]);
        let mut state = InventoryUi::default();
        state.open_animation(&ctx, &inv, Uuid::from_u128(11));
        assert!(state.preview.is_none() && state.windows.is_empty());
        for _ in 0..3 {
            state.open_animation(&ctx, &inv, asset);
            assert!(state.preview.is_none());
            assert_eq!(state.windows.len(), 1);
            assert_eq!(state.windows[0].state.preview, Some(item));
        }
        let mut main = InventoryUi::document(item);
        main.open_animation(&ctx, &inv, asset);
        assert_eq!(main.preview, Some(item));
        assert!(main.windows.is_empty());
    }

    #[test]
    fn cascade_notecards_keep_independent_drafts_and_restore_existing_items() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        let items = [Uuid::from_u128(1), Uuid::from_u128(2)];
        inv.add_items(
            items
                .map(|id| aurora_net::inventory::InvItem {
                    id,
                    asset_type: 7,
                    name: format!("Note {id}"),
                    ..Default::default()
                })
                .to_vec(),
        );
        let mut state = InventoryUi::default();
        let mut frame = 0;
        for (n, item) in items.into_iter().enumerate() {
            assert!(state.open_document(&ctx, item, 7, None));
            state.windows[n].state.load_document(7, true, &Ok(b"Original".to_vec()));
            for _ in 0..8 {
                frame += 1;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
                        time: Some(frame as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| {
                        for w in &mut state.windows {
                            show_document(
                                ui.ctx(),
                                &crate::theme::Theme::default().palette(),
                                &Icons::default(),
                                &inv,
                                &mut w.state,
                                &inv,
                                &Default::default(),
                                &mut InventoryPreferences::default(),
                                &Default::default(),
                            );
                        }
                    },
                );
                output.textures_delta.clear();
            }
            state.windows[n].state.preview_text = Some(Ok(format!("Draft {n}")));
            state.windows[n].state.document_changed();
        }
        let ids: Vec<_> = state
            .windows
            .iter()
            .zip(items)
            .map(|(w, item)| preview_window_id(w.id, item, 7))
            .collect();
        let rects: Vec<_> = ids
            .iter()
            .map(|id| ctx.memory(|m| m.area_rect(egui::Id::unique(id)).expect("note window")))
            .collect();
        assert!(((rects[1].min - rects[0].min) - egui::Vec2::splat(32.0)).length() < 1.0);
        crate::ui::widgets::minimize_floater(&ctx, &ids[0]);
        assert!(!state.open_document(&ctx, items[0], 7, None));
        assert!(crate::ui::widgets::floater_expand_pending(&ctx, &ids[0]));
        for _ in 0..8 {
            frame += 1;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    for w in &mut state.windows {
                        show_document(
                            ui.ctx(),
                            &crate::theme::Theme::default().palette(),
                            &Icons::default(),
                            &inv,
                            &mut w.state,
                            &inv,
                            &Default::default(),
                            &mut InventoryPreferences::default(),
                            &Default::default(),
                        );
                    }
                },
            );
            output.textures_delta.clear();
        }
        assert!(!crate::ui::widgets::floater_minimized(&ctx, &ids[0]));
        assert_eq!(state.windows.len(), 2);
        assert!(state.windows.iter().all(|w| w.root.is_nil() && !w.open && w.state.preview_dirty));
        assert_eq!(state.windows[0].state.preview_text, Some(Ok("Draft 0".into())));
        assert_eq!(state.windows[1].state.preview_text, Some(Ok("Draft 1".into())));
        assert_eq!(ctx.memory(|m| m.area_rect(egui::Id::unique(&ids[0]))), Some(rects[0]));
    }

    fn draft(text: &str) -> InventoryUi {
        let mut st = InventoryUi {
            preview: Some(Uuid::from_u128(1)),
            ..Default::default()
        };
        st.load_document(7, true, &Ok(Vec::new()));
        st.preview_text = Some(Ok(text.into()));
        st.document_changed();
        st
    }

    #[test]
    fn failed_save_keeps_the_draft_and_success_closes_only_after_acknowledgement() {
        let mut st = draft("Été 🐺");
        let request = Uuid::from_u128(2);
        st.start_content_save(request, 7, "Été 🐺".into(), true).expect("upload");
        assert!(st.preview.is_some());
        assert!(!st.finish_content_save(Uuid::from_u128(3), None));
        assert!(st.save_pending);
        assert!(st.finish_content_save(request, Some("HTTP 503")));
        assert!(st.preview_dirty && st.preview.is_some());
        assert_eq!(st.preview_text, Some(Ok("Été 🐺".into())));
        assert!(!st.save_pending);
        st.start_content_save(request, 7, "Été 🐺".into(), true).expect("retry");
        st.finish_content_save(request, None);
        assert!(st.preview.is_none());
        assert!(!st.preview_dirty);
    }

    #[test]
    fn undo_restores_pristine_and_refresh_preserves_unsaved_changes() {
        let mut st = draft("Texte modifié");
        st.load_document(7, true, &Ok(b"old content".to_vec()));
        assert_eq!(st.preview_text, Some(Ok("Texte modifié".into())));
        st.preview_text = Some(Ok(String::new()));
        st.document_changed();
        assert!(!st.preview_dirty);
    }

    #[test]
    fn saving_one_window_does_not_mark_a_second_draft_saved() {
        let mut a = draft("Première fenêtre");
        let mut b = draft("Autre brouillon");
        let request = Uuid::from_u128(2);
        a.start_content_save(request, 7, "Première fenêtre".into(), false).expect("save");
        assert!(!b.finish_content_save(request, None));
        a.finish_content_save(request, None);
        assert!(!a.preview_dirty && b.preview_dirty);
        assert_eq!(b.preview_text, Some(Ok("Autre brouillon".into())));
    }
}
