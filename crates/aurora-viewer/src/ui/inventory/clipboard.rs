// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfolderview.cpp, llui/llfolderview.h, llui/llfolderviewitem.cpp,
//   llui/llfolderviewitem.h, newview/llinventorybridge.cpp,
//   newview/llpanelmaininventory.cpp, newview/llpanelmaininventory.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLFolderView::copy/cut/paste and LLInvFVBridge clipboard rules
//! (Firestorm indra/llui/llfolderview.cpp and newview/llinventorybridge.cpp,
//! originally LGPL 2.1). Menus and keyboard share the same inventory clipboard.

use super::*;

/// LLFolderViewItem::isFadeItem / draw (indra/llui/llfolderviewitem.cpp):
/// a cut folder fades its descendants too, without disabling their controls.
#[derive(Default)]
pub(super) struct CutRows {
    ids: Vec<Uuid>,
    roots: HashSet<Uuid>,
}

pub(super) fn prepare(st: &mut InventoryUi) {
    if st.cut && st.cut_rows.ids != st.clipboard {
        st.cut_rows.ids.clone_from(&st.clipboard);
        st.cut_rows.roots = st.clipboard.iter().copied().collect();
    }
}

pub(super) fn opacity(inv: &Inventory, st: &InventoryUi, id: Uuid) -> f32 {
    // Only visible rows walk their ancestors. Never expand or scan a cut
    // folder's entire contents on the frame thread.
    if st.cut && rules::ancestors(inv, id).any(|id| st.cut_rows.roots.contains(&id)) {
        0.5
    } else {
        1.0
    }
}

impl InventoryUi {
    /// Cancel the shared cut in every inventory window. Copy remains reusable.
    pub fn cancel_cut(&mut self) {
        if self.cut {
            self.clipboard_edited = true;
            self.clipboard.clear();
            self.cut = false;
            self.consume_clipboard = false;
        }
        for window in &mut self.windows {
            window.state.cancel_cut();
        }
    }

    /// Called before fields consume input, even while Inventory is closed.
    pub fn clipboard_input(&mut self, events: &[egui::Event]) {
        self.cut_cancelled = false;
        for event in events {
            match event {
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => {
                    // this Esc is spent on the cut: the list keeps its selection
                    self.cut_cancelled |= self.cut;
                    self.cancel_cut();
                }
                egui::Event::Paste(text) => self.clipboard_changed(Some(text)),
                _ => {}
            }
        }
        for window in &mut self.windows {
            window.state.cut_cancelled = self.cut_cancelled;
        }
    }

    /// The Windows counter also catches asynchronous image copies and other
    /// applications changing the clipboard without taking keyboard focus.
    pub fn native_clipboard_changed(&mut self) -> bool {
        #[cfg(windows)]
        {
            // SAFETY: this reads the calling desktop's change counter, with
            // no pointers, ownership transfer or clipboard lock required.
            let sequence = unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
            sequence != 0 && self.clipboard_sequence.replace(sequence) != Some(sequence)
        }
        #[cfg(not(windows))]
        false
    }

    /// Check only on native changes or focus return; never poll clipboard text.
    pub fn clipboard_changed(&mut self, text: Option<&str>) {
        if self.cut && !holds_marker(self, text.unwrap_or_default()) {
            self.cancel_cut();
        }
    }

    /// A copy from any other viewer field replaces the cut's native marker.
    pub fn clipboard_output(&mut self, commands: &[egui::OutputCommand]) {
        for command in commands.iter().rev() {
            match command {
                egui::OutputCommand::CopyText(text) => {
                    self.clipboard_changed(Some(text));
                    break;
                }
                egui::OutputCommand::CopyImage(_) => {
                    self.cancel_cut();
                    break;
                }
                _ => {}
            }
        }
    }
}

pub(super) fn focus_id(st: &InventoryUi) -> egui::Id {
    egui::Id::unique(("inventory_clipboard_focus", st.ui_id))
}

pub(super) fn request_focus(ui: &egui::Ui, st: &mut InventoryUi) {
    request_focus_ctx(ui.ctx(), st);
}

/// Hands the keyboard back to the list when a modal or a preview over it
/// closes. egui keeps the closed window as the top layer for one more pass,
/// so this request is dropped and blocks [`list_focus`]'s restore; the restore
/// window is moved two passes on (a preview's own text field keeps the focus
/// for one more) so the list takes it once nothing is above it.
pub(super) fn return_focus(ctx: &egui::Context, st: &mut InventoryUi) {
    request_focus_ctx(ctx, st);
    st.list_focus_frame = Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) + 2);
    // run those passes now, not at the next input
    ctx.request_repaint();
}

fn pending_focus_id() -> egui::Id {
    egui::Id::unique("inventory_pending_focus")
}

/// The originating list and the frame from which it may take focus.
type PendingFocus = (egui::Id, u64);

/// Hands the keyboard back to `focus` (a list's [`focus_id`]) once the window
/// above it is gone. A document lives in a window state of its own, so the
/// request waits in the context for the list that opened it to take it.
pub(crate) fn return_focus_to(ctx: &egui::Context, focus: egui::Id) {
    let at = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) + 2;
    ctx.data_mut(|d| d.insert_temp(pending_focus_id(), Some((focus, at))));
    ctx.request_repaint();
}

/// The document `st` closed: ask the list that opened it for the keyboard.
pub(super) fn return_document_focus(ctx: &egui::Context, st: &mut InventoryUi) {
    if let Some(owner) = st.document_owner.take() {
        return_focus_to(ctx, owner);
    }
}

fn request_focus_ctx(ctx: &egui::Context, st: &mut InventoryUi) {
    st.list_focus_frame = Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT));
    ctx.memory_mut(|m| {
        m.request_focus(focus_id(st));
        m.set_focus_lock_filter(focus_id(st), list_filter(st));
    });
}

/// The keys the focused list keeps from egui's focus moves: the arrows, and
/// Tab in the split view (`split_tab`).
fn list_filter(st: &InventoryUi) -> egui::EventFilter {
    egui::EventFilter {
        vertical_arrows: true,
        horizontal_arrows: true,
        tab: st.other_pane.is_some(),
        ..Default::default()
    }
}

/// The split view: Tab (or Shift+Tab) in one pane's list gives the keyboard
/// to the other's, as in Dolphin's split view and the two-panel file
/// managers, rather than to the next widget.
pub(super) fn split_tab(ctx: &egui::Context, a: &mut InventoryUi, b: &mut InventoryUi) {
    let (fa, fb) = (focus_id(a), focus_id(b));
    ctx.memory_mut(|m| {
        m.set_focus_lock_filter(fa, list_filter(a));
        m.set_focus_lock_filter(fb, list_filter(b));
    });
    let (in_a, in_b) = ctx.memory(|m| (m.has_focus(fa), m.has_focus(fb)));
    if !(in_a || in_b) || a.rename.is_some() || b.rename.is_some() {
        return;
    }
    let (current, other) = if in_a { (a, b) } else { (b, a) };
    // Enter acts in the pane it was pressed in: a Tab after it is dropped
    // with the frame's other keys (`keyboard::settle`), one before it gives
    // the keyboard, and that Enter, to the other pane, settled when it draws. Ctrl+W
    // in the frame is a command, which cancels Enter, here, before the Tab
    // is read: when it closes a tab of this pane (as `close_tab` does in a
    // single list), or with a Tab, so the Tab moves as it does with no
    // Enter and Ctrl+W closes what it closes then (a tab of the other pane,
    // or the window). The other keys then act as they are.
    let (tab, enter) = ctx.input(|i| {
        let tab = i.events.iter().position(super::keyboard::is_focus_tab);
        (tab, i.events.iter().position(super::keyboard::is_enter))
    });
    let tab_first = tab.zip(enter).is_some_and(|(tab, enter)| tab < enter);
    if enter.is_some() && (tab.is_some() || current.tabs.len() > 1) && crate::ui::close_key::asked(ctx, egui::Id::unique("inventory")) {
        ctx.input_mut(|i| i.events.retain(|event| !super::keyboard::is_enter(event)));
    }
    if !tab_first {
        super::keyboard::settle(ctx, current);
    }
    let pressed =
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) | i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
    if pressed {
        request_focus_ctx(ctx, other);
    }
}

fn list_focused_id() -> egui::Id {
    egui::Id::unique("inventory_list_focused_frame")
}

/// An inventory list had the keyboard in the last frame drawn (keys reach
/// the viewer before the frame that draws the list): whether it was the
/// explorer (`aurora::Frame::explorer`), None when no list had it.
pub(super) fn list_focused_recently(ctx: &egui::Context) -> Option<bool> {
    let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data(|d| d.get_temp::<(u64, bool)>(list_focused_id()))
        .filter(|(at, _)| at + 1 >= now)
        .map(|(_, explorer)| explorer)
}

pub(super) fn list_has_focus(ui: &egui::Ui, st: &InventoryUi) -> bool {
    ui.is_enabled() && ui.memory(|m| m.allows_interaction(ui.layer_id())) && list_has_keys(ui.ctx(), st)
}

/// [`list_has_focus`] before the window draws (no `Ui` yet), without the
/// layer's check: `keyboard::settle` adds the modal one.
pub(super) fn list_has_keys(ctx: &egui::Context, st: &InventoryUi) -> bool {
    st.dialog.is_none() && ctx.memory(|m| m.has_focus(focus_id(st))) && !ctx.text_edit_focused() && !egui::Popup::is_any_open(ctx)
}

/// A click on a list's empty space selects nothing, as in a file manager, in
/// every layout and both styles; Ctrl or Shift keep the selection. New
/// Folder with nothing selected then creates in the inventory's root
/// (#4740). The Legacy Viewer keeps its selection there
/// (`LLFolderView::handleMouseDown`), but its "+" New Folder never uses the
/// selection (`LLPanelMainInventory::doCreate`), where Aurora's does: a
/// visible difference. A real click only: egui also "clicks" a focused
/// widget on Enter or Space, which would drop the selection Alt+Enter is
/// about to open.
pub(super) fn blank_click(ui: &egui::Ui, st: &mut InventoryUi, response: &egui::Response) {
    if response.clicked()
        && ui.input(|i| i.pointer.any_click())
        && !ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift)
    {
        st.selection.clear();
        st.selected = None;
        st.focus = None;
        st.anchor = None;
    }
}

/// A stable focus target survives scrolling selected rows out of the viewport.
/// Register the background before the rows so their clicks take precedence.
pub(super) fn list_focus(ui: &mut egui::Ui, st: &mut InventoryUi, height: f32) {
    let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), height));
    let response = ui.interact(rect, focus_id(st), egui::Sense::click());
    if ui.memory(|m| m.has_focus(focus_id(st))) {
        let now = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
        let explorer = st.aurora.is_some_and(|frame| frame.explorer);
        ui.ctx().data_mut(|d| d.insert_temp(list_focused_id(), (now, explorer)));
    }
    // the explorer's right-click on its empty space: the menu of the folder shown (Windows Explorer's
    // and Dolphin's menu of the empty space)
    // Recent, Worn and Favorites too, with New into each type's folder
    // (`context_catalog::build_background`)
    if response.secondary_clicked()
        && ui.input(|i| i.pointer.any_click())
        && st
            .aurora
            .is_some_and(|frame| frame.layout != super::aurora::Layout::Compact && (frame.explorer || st.tab != 0))
        && let Some(pos) = response.interact_pointer_pos()
    {
        st.row_menu = Some((st.browse, pos));
        st.background_menu = true;
    }
    blank_click(ui, st, &response);
    let leaving = ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_none_or(|pos| !rect.contains(pos))
            || i.key_pressed(egui::Key::Tab)
            || i.key_pressed(egui::Key::Escape)
    });
    if leaving {
        st.list_focus_frame = None;
    }
    // A document opened from this list closed: take the keyboard back once
    // the window above is gone and no other widget holds it. The window can
    // outlive the close by a pass or two, so the request stays a few passes.
    let now = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let focused = ui.memory(|m| m.focused());
    if let Some((focus, at)) = ui.ctx().data(|d| d.get_temp::<Option<PendingFocus>>(pending_focus_id())).flatten() {
        if focus == focus_id(st) {
            if leaving || now > at + 2 {
                ui.ctx().data_mut(|d| d.remove_temp::<Option<PendingFocus>>(pending_focus_id()));
            } else if now >= at
                && ui.is_enabled()
                && st.dialog.is_none()
                && !egui::Popup::is_any_open(ui.ctx())
                && focused.is_none()
                && ui.memory(|m| m.allows_interaction(ui.layer_id()))
            {
                ui.ctx().data_mut(|d| d.remove_temp::<Option<PendingFocus>>(pending_focus_id()));
                request_focus(ui, st);
            } else {
                ui.ctx().request_repaint();
            }
        } else if now > at + 2 {
            ui.ctx().data_mut(|d| d.remove_temp::<Option<PendingFocus>>(pending_focus_id()));
        }
    }
    // A discarded sizing pass can omit the list and trigger egui's focus
    // dead-man switch. Restore only its immediately preceding focus request,
    // with no other focused widget, click outside, Tab, Escape or modal.
    let restore = !leaving
        && ui.is_enabled()
        && st.dialog.is_none()
        && !egui::Popup::is_any_open(ui.ctx())
        && st
            .list_focus_frame
            .is_some_and(|frame| ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) <= frame + 1)
        && ui.memory(|m| m.focused().is_none() && m.allows_interaction(ui.layer_id()));
    // The list already holds the keyboard: keep its focus-lock filter and the
    // restore deadline up to date without requesting focus again. A request on
    // every frame makes egui interrupt the input method each time, so a name
    // could never be composed (#3889, `controls::ShotNaming`).
    let focused = response.has_focus();
    if focused {
        st.list_focus_frame = Some(now);
        ui.memory_mut(|m| m.set_focus_lock_filter(focus_id(st), list_filter(st)));
    }
    if (response.clicked() && !focused) || restore {
        request_focus(ui, st);
    }
    if response.has_focus()
        && ui.is_enabled()
        && st.dialog.is_none()
        && !ui.ctx().text_edit_focused()
        && !egui::Popup::is_any_open(ui.ctx())
    {
        // Offer native composition at the list, as the residents' list does
        // (ui/people/type_ahead.rs): the type-ahead accepts IME commits, so a
        // name outside ASCII can be composed and typed.
        let to_global = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or_default();
        let cursor = egui::Rect::from_min_size(rect.min, egui::vec2(1.0, ui.spacing().interact_size.y));
        ui.output_mut(|out| {
            out.ime = Some(egui::output::IMEOutput {
                purpose: egui::IMEPurpose::Normal,
                rect: to_global * rect,
                cursor_rect: to_global * cursor,
                should_interrupt_composition: false,
            });
        });
    }
}

pub(super) fn copy_allowed(inv: &Inventory, ids: &[Uuid]) -> bool {
    !ids.is_empty()
        && ids.iter().all(|id| {
            inv.folders.contains_key(id)
                || inv
                    .items
                    .get(id)
                    .is_some_and(|it| rules::held(inv, it) & rules::COPY != 0 || !matches!(it.asset_type, 2 | 49))
        })
}

pub(super) fn store(ctx: &egui::Context, st: &mut InventoryUi, ids: Vec<Uuid>, cut: bool) {
    if let Some(id) = ids.first() {
        // egui-winit translates Ctrl+V into Paste only for nonempty OS text.
        // Keep the UUID marker used by the context menu; never import UUIDs
        // supplied by external text into the inventory clipboard.
        ctx.copy_text(id.to_string());
    }
    st.clipboard = ids;
    st.cut = cut;
    st.clipboard_edited = true;
    st.consume_clipboard = false;
}

/// Ctrl+C / Ctrl+X: `ids` go on the clipboard when they may be copied, or
/// all moved for a cut; `false` leaves the clipboard as it was.
pub(crate) fn offer(
    ctx: &egui::Context,
    inv: &Inventory,
    st: &mut InventoryUi,
    ids: Vec<Uuid>,
    cut: bool,
    protected: &HashSet<Uuid>,
    rlva: &crate::world::rlva::WearLocks,
) -> bool {
    let allowed = if cut {
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| rules::relocatable(inv, *id, protected) && rlva.removable(inv, *id))
    } else {
        copy_allowed(inv, &ids)
    };
    if allowed {
        store(ctx, st, ids, cut);
    }
    allowed
}

/// Ctrl+V pastes only while the system clipboard still holds the marker
/// `store` left: another application or a text field may have replaced it,
/// and must not paste an old inventory selection.
pub(crate) fn holds_marker(st: &InventoryUi, text: &str) -> bool {
    st.clipboard.first().is_some_and(|id| text.trim() == id.to_string())
}

/// Ctrl+C, Ctrl+X or Ctrl+V in Appearance, on this same clipboard. A paste
/// with an outfit selected takes items into that outfit, and folders beside
/// it, in its group (or into the group, when a group is selected).
pub fn appearance_request(
    ctx: &egui::Context,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    request: crate::ui::appearance::ClipboardRequest,
) -> Vec<InvAction> {
    use crate::ui::appearance::{ClipboardRequest, PasteTo};
    use crate::world::outfit_folders;
    let mut actions = Vec::new();
    match request {
        ClipboardRequest::Store { ids, cut } => {
            if !offer(ctx, inv, st, ids, cut, &prefs.protected, &facts.rlva) {
                st.message = aurora_i18n::tr!("ui-appearance-clipboard-cannot-take").into();
            }
        }
        ClipboardRequest::Paste { to, text } => {
            if !holds_marker(st, &text) {
                return actions;
            }
            let folders = st.clipboard.iter().all(|id| inv.folders.contains_key(id));
            let to = match to {
                PasteTo::Worn => crate::world::appearance::cof(inv),
                PasteTo::Outfit(Some(id)) if outfit_folders::container(inv, id) => Some(id),
                PasteTo::Outfit(Some(id)) if folders => rules::parent(inv, id).filter(|parent| outfit_folders::container(inv, *parent)),
                PasteTo::Outfit(Some(id)) => Some(id),
                PasteTo::Outfit(None) if folders => outfit_folders::my_outfits(inv),
                PasteTo::Outfit(None) => {
                    st.message = aurora_i18n::tr!("ui-appearance-clipboard-select-an-outfit").into();
                    None
                }
            };
            if let Some(to) = to {
                paste(inv, to, false, st, prefs, facts, &mut actions);
            }
        }
    }
    actions
}

/// Whether Paste (not as link) into `to` would go through: the outfit rules
/// for the outfit folders, the inventory's elsewhere.
pub(super) fn paste_allowed(inv: &Inventory, st: &InventoryUi, to: Uuid, prefs: &InventoryPreferences, facts: &Facts) -> bool {
    if rules::received_purchase_folder(inv, to) {
        return !st.cut && rules::received_purchase_copy_allowed(inv, &st.clipboard, to);
    }
    match crate::world::outfit_paste::plan(inv, &st.clipboard, to, st.cut, &prefs.protected) {
        Ok(crate::world::outfit_paste::Paste::Inventory) => {
            rules::paste_allowed(inv, &st.clipboard, to, st.cut, false, &prefs.protected, &facts.worn)
        }
        plan => plan.is_ok(),
    }
}

pub(super) fn paste(
    inv: &Inventory,
    to: Uuid,
    links: bool,
    st: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    let cut = st.cut && !links;
    if !links && rules::received_purchase_folder(inv, to) && !st.clipboard.is_empty() {
        if cut {
            st.message = aurora_i18n::tr!("received-inbox-copy-only").into();
            return;
        }
        match rules::copy_into_received_purchase(inv, &st.clipboard, to) {
            Ok(change) => {
                st.message.clear();
                st.consume_clipboard = false;
                actions.push(InvAction::Edit(change));
            }
            Err(reason) => st.message = reason,
        }
        return;
    }
    let ids = st.clipboard.clone();
    if let Some(consume) = paste_ids(inv, &ids, to, cut, links, st, prefs, facts, actions) {
        st.consume_clipboard = consume;
    }
}

/// Paste or Paste as link of `ids` into `to`, by the routes of each place:
/// the Marketplace's own paste, the outfit folders' rules, the inventory's
/// elsewhere. A drag that copies or links goes the same way (`drag.rs`).
/// Returns whether the clipboard is to be consumed once the change lands
/// (None: the clipboard is not concerned).
#[allow(clippy::too_many_arguments)]
pub(super) fn paste_ids(
    inv: &Inventory,
    ids: &[Uuid],
    to: Uuid,
    cut: bool,
    links: bool,
    st: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) -> Option<bool> {
    if !links && crate::world::marketplace::root(inv).is_some_and(|root| rules::under(inv, to, root)) {
        actions.push(InvAction::MarketplacePaste {
            to,
            ids: ids.to_vec(),
            copy: !cut,
        });
        return None;
    }
    if !links {
        match crate::world::outfit_paste::plan(inv, ids, to, cut, &prefs.protected) {
            Ok(crate::world::outfit_paste::Paste::Inventory) => {}
            Ok(crate::world::outfit_paste::Paste::Edit(change)) => {
                st.message.clear();
                actions.push(InvAction::Edit(change));
                return Some(cut);
            }
            // dropToOutfit into the Current Outfit wears, and leaves the
            // clipboard as it was.
            Ok(crate::world::outfit_paste::Paste::Wear(items)) => {
                st.message.clear();
                actions.push(InvAction::Appearance(crate::world::appearance::Action::WearItems {
                    items,
                    replace: true,
                    point: 0,
                }));
                return None;
            }
            Err(reason) => {
                st.message = reason;
                return Some(false);
            }
        }
    }
    match rules::paste(inv, ids, to, cut, links, &prefs.protected, &facts.worn) {
        Ok(change) => {
            st.message.clear();
            actions.push(InvAction::Edit(change));
            Some(cut)
        }
        Err(reason) => {
            st.message = reason;
            Some(false)
        }
    }
}

/// Enter for the explorer while its folder is listed (`aurora::explorer_list`),
/// before the rest of `shortcuts` runs after its drop zones, as in every
/// other list. A Delete or Shift+Delete pressed in the same frame goes first
/// there, behind the drops (`shortcuts`), and that Enter is dropped. Nothing
/// opens while a row is being renamed. A Copy, Cut or Paste before Enter in
/// the frame runs first, on the folder and selection Enter leaves.
pub(super) fn explorer_open(
    ui: &mut egui::Ui,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    if !list_has_focus(ui, st) || st.rename.is_some() || deletes_pressed(ui.ctx()) {
        return;
    }
    // a row clicked in this frame may have given the list the keyboard after
    // its first settle, which then skipped it: settle before the keys around
    // Enter are read (a second call finds nothing left to do)
    super::keyboard::settle_enter(ui, st);
    // a copy, cut or paste pressed before Enter acts on the folder and the
    // selection Enter is about to leave, in key order
    let root = st.browse;
    for event in clipboard_before_enter(ui) {
        clipboard_event(ui, inv, root, st, prefs, facts, actions, event);
    }
    super::keyboard::open_shortcut(ui, inv, st, prefs, facts, actions);
}

/// Takes the Copy, Cut and Paste events that come before this frame's Enter
/// out of the input, in their order.
fn clipboard_before_enter(ui: &mut egui::Ui) -> Vec<egui::Event> {
    ui.input_mut(|input| {
        let Some(enter) = input.events.iter().position(super::keyboard::is_enter) else {
            return Vec::new();
        };
        let mut taken = Vec::new();
        let mut at = 0;
        input.events.retain(|event| {
            let before = at < enter;
            at += 1;
            if before && matches!(event, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)) {
                taken.push(event.clone());
                false
            } else {
                true
            }
        });
        taken
    })
}

/// Whether this frame holds a Delete or a Shift+Delete (Purge) for the
/// list, which go first and drop that frame's Enter (`shortcuts`).
pub(super) fn deletes_pressed(ctx: &egui::Context) -> bool {
    super::delete::pressed(ctx)
        || super::shortcuts::pressed(ctx, super::shortcuts::Command::Purge)
        || (purge_cut(ctx) && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Cut))))
}

/// Windows: egui-winit turns Shift+Delete into a Cut (its old Windows
/// meaning); a Cut with these keys down is the list's Shift+Delete, which
/// purges instead.
fn purge_cut(ctx: &egui::Context) -> bool {
    cfg!(target_os = "windows")
        && ctx.input(|i| i.modifiers.shift && !i.modifiers.command)
        && super::shortcuts::get(ctx).keeps(
            &crate::keybinds::Input::key(winit::keyboard::KeyCode::Delete),
            false,
            true,
            false,
            true,
        )
}

pub(super) fn shortcuts(
    ui: &mut egui::Ui,
    inv: &Inventory,
    root: Uuid,
    st: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    if !list_has_focus(ui, st) {
        return;
    }
    // settled again before any key is read here, as in `explorer_open`
    super::keyboard::settle_enter(ui, st);
    let delete_pressed = deletes_pressed(ui.ctx());
    if !actions
        .iter()
        .any(|action| matches!(action, InvAction::Edit(_) | InvAction::Delete(_)))
    {
        super::delete::shortcut(ui, inv, st, prefs, facts, actions);
    }
    if delete_pressed {
        // A Delete or Shift+Delete pressed in the same frame wins, whether it
        // goes ahead, asks or is refused: an Enter never opens what is going
        // to the Trash, never empties the selection a purge (`commands`, below)
        // acts on, nor runs after the explorer's folder is no longer listed
        // (`explorer_open`).
        super::keyboard::take_enter(ui);
    }
    if st.dialog.is_some() || st.rename.is_some() {
        return;
    }
    let mut root = root;
    if !delete_pressed {
        // a copy, cut or paste pressed before Enter acts on the folder and the
        // selection Enter is about to leave (the Legacy single folder window
        // goes into a folder), in key order, as in the explorer
        for event in clipboard_before_enter(ui) {
            clipboard_event(ui, inv, root, st, prefs, facts, actions, event);
        }
        let shown = st.browse;
        super::keyboard::open_shortcut(ui, inv, st, prefs, facts, actions);
        // the keys after Enter act in the folder it went into, as the
        // explorer's do (`explorer_list`)
        if root == shown {
            root = st.browse;
        }
    }
    super::keyboard::commands(ui, inv, root, st, prefs, facts, actions);
    // egui-winit consumes the physical C/X/V presses and emits these native
    // clipboard events instead. Testing key_pressed(C) would miss real input.
    let mut events = Vec::new();
    ui.input_mut(|input| {
        input.events.retain(|event| {
            if matches!(event, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)) {
                events.push(event.clone());
                false
            } else {
                true
            }
        });
    });
    for event in events {
        clipboard_event(ui, inv, root, st, prefs, facts, actions, event);
    }
}

/// One Copy, Cut or Paste event for the list, skipped behind a drop or an
/// edit queued in the frame.
#[allow(clippy::too_many_arguments)]
fn clipboard_event(
    ui: &egui::Ui,
    inv: &Inventory,
    root: Uuid,
    st: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
    event: egui::Event,
) {
    if st.pending.is_some()
        || actions
            .iter()
            .any(|action| matches!(action, InvAction::Edit(_) | InvAction::Delete(_)))
    {
        return;
    }
    match event {
        egui::Event::Cut if purge_cut(ui.ctx()) => {
            super::keyboard::purge(inv, st, prefs, facts, actions);
        }
        egui::Event::Copy | egui::Event::Cut => {
            let mut ids: Vec<_> = st.selection.iter().copied().collect();
            ids.sort();
            offer(
                ui.ctx(),
                inv,
                st,
                ids,
                matches!(event, egui::Event::Cut),
                &prefs.protected,
                &facts.rlva,
            );
        }
        egui::Event::Paste(text) => {
            if !holds_marker(st, &text) {
                return;
            }
            let to = st.selected.filter(|id| st.selection.contains(id)).map_or(root, |id| {
                if inv.folders.contains_key(&id) {
                    id
                } else {
                    rules::parent(inv, id).unwrap_or(root)
                }
            });
            if rules::in_type(inv, to, 50) || paste_allowed(inv, st, to, prefs, facts) {
                paste(inv, to, false, st, prefs, facts, actions);
            }
        }
        _ => {}
    }
}

fn demo_mode() -> Option<&'static str> {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MODE.get_or_init(|| {
        std::env::var("AURORA_DEMO_INVENTORY").ok().filter(|mode| {
            mode.starts_with("clipboard")
                || mode.starts_with("aurora-clipboard")
                || mode.starts_with("search-selection")
                || mode.starts_with("keyboard")
                || mode.starts_with("aurora-keyboard")
                || mode.starts_with("type-ahead-ime")
                || mode.starts_with("aurora-type-ahead-ime")
                || matches!(mode.as_str(), "ime" | "aurora-ime")
                || mode.starts_with("enter")
                || mode == "aurora-explorer-enter"
                || mode.contains("rename-focus")
                || mode.contains("rename-window")
        })
    })
    .as_deref()
    .map(|mode| mode.strip_prefix("aurora-").unwrap_or(mode))
}

pub(super) fn demo_row(response: &egui::Response, st: &InventoryUi, item: Uuid) {
    if demo_mode().is_some() || super::delete::demo_enabled() || crate::demo::texture_library::inventory_drag_enabled() {
        // The row's center can hit an inline action in the explorer. Delete
        // fixtures select on the label side, like the native-input tests.
        let point = if super::delete::demo_enabled() {
            response.rect.left_center() + egui::vec2(response.rect.width().min(60.0) * 0.5, 0.0)
        } else {
            response.rect.center()
        };
        // Whether the row was drawn this frame with its whole height inside
        // the list's clip, within a pixel: a row scrolled to the bottom ends
        // on the clip's edge. A wide row runs past the clip sideways.
        let shown = (
            response.ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT),
            response.interact_rect.height() + 1.0 >= response.rect.height(),
        );
        response.ctx.data_mut(|data| {
            data.insert_temp(egui::Id::unique(("clipboard_demo_row", st.ui_id, item)), point);
            data.insert_temp(egui::Id::unique(("clipboard_demo_row_shown", st.ui_id, item)), shown);
            if demo_mode().is_some_and(|mode| mode.starts_with("keyboard-click-")) {
                data.insert_temp(egui::Id::unique(("inventory_demo_click_row", st.ui_id, item)), response.rect);
            }
        });
    }
}

pub(super) fn demo_viewport<R>(ctx: &egui::Context, st: &InventoryUi, out: &egui::scroll_area::ScrollAreaOutput<R>) {
    if demo_mode().is_some_and(|mode| mode.starts_with("keyboard-click-")) {
        let viewport = (out.id, out.inner_rect, out.state.unclamped_offset());
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(("inventory_demo_click_viewport", st.ui_id)), viewport));
    }
}

/// The demo must target the actual scroll area: list() clears scroll_restore
/// before drawing, since that field belongs to tab/update restoration.
pub(super) fn position_click_demo(
    ctx: &egui::Context,
    st: &mut InventoryUi,
    row: egui::Rect,
    viewport: (egui::Id, egui::Rect, egui::Vec2),
    top: bool,
) -> f32 {
    let (area, clip, mut offset) = viewport;
    let edge = if top { clip.top() } else { clip.bottom() };
    offset.y = (offset.y + row.top() - edge + row.height() / 2.0).max(0.0);
    st.scroll_hold = None;
    super::super::widgets::scroll_offset::set(ctx, area, offset);
    st.selected = None;
    st.selection.clear();
    offset.y
}

pub(super) fn demo_caret(response: &egui::Response, st: &InventoryUi, folder: Uuid) {
    if demo_mode().is_some() {
        response
            .ctx
            .data_mut(|data| data.insert_temp(egui::Id::unique(("clipboard_demo_caret", st.ui_id, folder)), response.rect.center()));
    }
}

pub(super) fn demo_search(response: &egui::Response, st: &InventoryUi) {
    if demo_mode().is_some_and(|mode| mode.starts_with("search-selection")) {
        response.ctx.data_mut(|data| {
            data.insert_temp(egui::Id::unique(("inventory_demo_search", st.ui_id)), response.rect);
        });
    }
}

/// Exercise actual rows with the same native events egui-winit emits for
/// Ctrl+C/X/V, without activating the OS window or reading OS clipboard text.
pub fn demo_events(ctx: &egui::Context, frame: u64, st: &mut InventoryUi) -> Vec<egui::Event> {
    let Some(mode) = demo_mode().filter(|mode| *mode != "clipboard") else {
        return Vec::new();
    };
    if matches!(mode, "rename-focus" | "rename-window") {
        if frame == 640 {
            super::super::widgets::place_floater(ctx, "inventory", egui::pos2(20.0, 56.0), egui::vec2(560.0, 750.0));
            for window in &st.windows {
                super::super::widgets::place_floater(
                    ctx,
                    &format!("inventory_{}", window.id),
                    egui::pos2(620.0, 56.0),
                    egui::vec2(560.0, 750.0),
                );
            }
        }
        let target = if mode == "rename-window" {
            st.windows.first().map(|w| &*w.state).unwrap_or(st)
        } else {
            st
        };
        if matches!(frame, 650 | 651)
            && let Some(pos) =
                ctx.data(|d| d.get_temp::<egui::Pos2>(egui::Id::unique(("clipboard_demo_row", target.ui_id, Uuid::from_u128(8100)))))
        {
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
        let key = match frame {
            670 => Some(egui::Key::F2),
            685 => Some(egui::Key::End),
            710 => Some(egui::Key::Enter),
            735 => Some(egui::Key::ArrowDown),
            _ => None,
        };
        if let Some(key) = key {
            return vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }];
        }
        if frame == 690 && target.rename.is_some() {
            // Keep the existing localized name: newly typed inventory text is ASCII.
            return vec![egui::Event::Text(" 2".into())];
        }
        if matches!(frame, 680 | 720 | 750) {
            log::info!(
                "demo inventory rename: frame={frame}, pane={}, renaming={}, list_focus={}, selected={:?}",
                target.ui_id,
                target.rename.is_some(),
                ctx.memory(|m| m.has_focus(focus_id(target))),
                target.selected
            );
        }
        return Vec::new();
    }
    if mode == "type-ahead-ime" {
        // Click Materials in the root, then commit "tex" as a Japanese IME
        // does: Textures is the next match below it.
        if matches!(frame, 650 | 651)
            && let Some(pos) =
                ctx.data(|d| d.get_temp::<egui::Pos2>(egui::Id::unique(("clipboard_demo_row", st.ui_id, crate::demo::u(19)))))
        {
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
        if frame == 665 {
            return vec![egui::Event::Ime(egui::ImeEvent::Commit("tex".into()))];
        }
        if frame == 700 {
            log::info!(
                "demo inventory type-ahead IME: frame={frame}, selected={:?}, prefix={:?}, list_focus={}",
                st.selected,
                st.type_ahead.text(),
                ctx.memory(|m| m.has_focus(focus_id(st)))
            );
        }
        return Vec::new();
    }
    if mode == "ime" {
        // scripts/test-ime-linux.py: click Animations so the list holds the
        // keyboard, then leave the keys to the system's input method and log
        // where they went once a second. No synthetic IME event.
        if matches!(frame, 650 | 651)
            && let Some(pos) =
                ctx.data(|d| d.get_temp::<egui::Pos2>(egui::Id::unique(("clipboard_demo_row", st.ui_id, crate::demo::u(10)))))
        {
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
        if frame >= 700 && frame.is_multiple_of(60) {
            log::info!(
                "demo inventory ime: frame={frame}, selected={:?}, prefix={:?}, list_focus={}",
                st.selected.map(|id| id.as_u128()),
                st.type_ahead.text(),
                ctx.memory(|m| m.has_focus(focus_id(st)))
            );
        }
        return Vec::new();
    }
    if mode == "explorer-enter" {
        // #5376: select the subfolder listed in the Medium explorer, keep the
        // list's keyboard, then Enter goes into it, as a double-click does.
        let folder = Uuid::from_u128(8001);
        if (640..680).contains(&frame) {
            st.selected = Some(folder);
            st.selection = HashSet::from([folder]);
            ctx.memory_mut(|memory| memory.request_focus(focus_id(st)));
        }
        if matches!(frame, 660 | 690) {
            log::info!("demo inventory explorer enter: frame={frame}, browse={}", st.browse.as_u128());
        }
        // let go of the key two frames on, or a tester's next Enter reads as
        // a repeat, which Enter does not act on
        if matches!(frame, 680 | 682) {
            return vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: frame == 680,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }];
        }
        return Vec::new();
    }
    if mode.starts_with("enter") {
        // Select and reveal the demo object, keep the list's keyboard, then
        // Enter puts it on and a second Enter takes it off once it is worn
        // (LLObjectBridge::openItem, as a double-click does).
        let item = Uuid::from_u128(8100);
        if (640..680).contains(&frame) {
            st.selected = Some(item);
            st.selection = HashSet::from([item]);
            st.reveal = Some(item);
            ctx.memory_mut(|memory| memory.request_focus(focus_id(st)));
        }
        if matches!(frame, 680 | 720) {
            return vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }];
        }
        return Vec::new();
    }
    if mode.starts_with("keyboard-click-") {
        // Prepare a half-visible row at either edge, then leave the actual
        // click to the human. The long demo folder gives both edges room.
        if frame == 620 {
            let geometry = ctx.data(|data| {
                let row = data.get_temp::<egui::Rect>(egui::Id::unique(("inventory_demo_click_row", st.ui_id, Uuid::from_u128(11000))))?;
                let viewport =
                    data.get_temp::<(egui::Id, egui::Rect, egui::Vec2)>(egui::Id::unique(("inventory_demo_click_viewport", st.ui_id)))?;
                Some((row, viewport))
            });
            if let Some((row, viewport)) = geometry {
                let offset = position_click_demo(ctx, st, row, viewport, mode.ends_with("top"));
                log::info!("demo inventory click edge: mode={mode}, target=11000, offset={offset}");
            }
        }
        return Vec::new();
    }
    if mode.starts_with("keyboard") || mode.starts_with("aurora-keyboard") {
        if matches!(frame, 650 | 651)
            && let Some(pos) =
                ctx.data(|data| data.get_temp::<egui::Pos2>(egui::Id::unique(("clipboard_demo_row", st.ui_id, Uuid::from_u128(8100)))))
        {
            return vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 650,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
        }
        // Left from the object selects its folder, Left again closes it,
        // Right opens it again.
        if mode.ends_with("keyboard-fold") {
            let folder = Uuid::from_u128(8000);
            if matches!(frame, 690 | 720) {
                log::info!(
                    "demo inventory keyboard fold: frame={frame}, selected={:?}, folder_selected={}, folder_open={}",
                    st.selected,
                    st.selected == Some(folder),
                    st.plain.is_open(folder)
                );
            }
            let key = match frame {
                665 | 680 => egui::Key::ArrowLeft,
                700 => egui::Key::ArrowRight,
                _ => return Vec::new(),
            };
            return vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }];
        }
        // Down from the object, past the bottom of the list: it scrolls so
        // the selected row is drawn whole, at any font scale.
        if mode.ends_with("keyboard-down") {
            if frame == 720 {
                let shown = st.selected.and_then(|id| {
                    ctx.data(|data| data.get_temp::<(u64, bool)>(egui::Id::unique(("clipboard_demo_row_shown", st.ui_id, id))))
                });
                log::info!(
                    "demo inventory keyboard down: frame={frame}, selected={:?}, drawn_whole={}",
                    st.selected,
                    shown.is_some_and(|(drawn, whole)| whole && drawn + 1 >= ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT))
                );
            }
            if !(660..=688).contains(&frame) || !frame.is_multiple_of(4) {
                return Vec::new();
            }
            return vec![egui::Event::Key {
                key: egui::Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }];
        }
        if matches!(frame, 665 | 680 | 710) {
            log::info!(
                "demo inventory keyboard input: focused={:?}, list_focus={}, text={}, popup={}, window_focus={}",
                ctx.memory(|m| m.focused()),
                ctx.memory(|m| m.has_focus(focus_id(st))),
                ctx.text_edit_focused(),
                egui::Popup::is_any_open(ctx),
                ctx.input(|i| i.focused)
            );
            return vec![
                egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
                egui::Event::Key {
                    key: if frame == 710 { egui::Key::ArrowUp } else { egui::Key::ArrowDown },
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                },
            ];
        }
        if matches!(frame, 690 | 720) {
            log::info!(
                "demo inventory keyboard: frame={frame}, selected_count={}, active={:?}, visible={}",
                st.selection.len(),
                st.selected,
                st.selected.is_some_and(|id| st.visible.contains(&id))
            );
        }
        return Vec::new();
    }
    if mode.starts_with("search-selection") {
        let keyboard = mode == "search-selection-keyboard";
        let pos = match frame {
            650 | 651 => ctx.data(|d| d.get_temp::<egui::Pos2>(egui::Id::unique(("clipboard_demo_row", st.ui_id, Uuid::from_u128(11490))))),
            720 | 721 => ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_demo_search", st.ui_id))))
                .map(|rect| {
                    if keyboard {
                        rect.left_center() + egui::vec2(15.0, 0.0)
                    } else {
                        rect.right_center() - egui::vec2(14.0, 0.0)
                    }
                }),
            _ => None,
        };
        if let Some(pos) = pos {
            return vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 650 || frame == 720,
                    modifiers: Default::default(),
                },
            ];
        }
        if keyboard && matches!(frame, 730 | 731) {
            return vec![egui::Event::Key {
                key: if frame == 730 { egui::Key::A } else { egui::Key::Backspace },
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: if frame == 730 {
                    egui::Modifiers::COMMAND
                } else {
                    egui::Modifiers::NONE
                },
            }];
        }
        if frame == 800 {
            log::info!(
                "demo inventory search selection: query_empty={}, selected={:?}, visible={}",
                st.search.is_empty(),
                st.selected,
                st.selected.is_some_and(|id| st.visible.contains(&id))
            );
        }
        return Vec::new();
    }
    let window = mode == "clipboard-window";
    if mode == "clipboard-progress" {
        super::progress::demo(frame, st);
        return Vec::new();
    }
    if frame == 640 {
        super::super::widgets::place_floater(ctx, "inventory", egui::pos2(20.0, 56.0), egui::vec2(680.0, 850.0));
        for (index, w) in st.windows.iter().enumerate() {
            super::super::widgets::place_floater(
                ctx,
                &format!("inventory_{}", w.id),
                egui::pos2(730.0, 56.0 + index as f32 * 460.0),
                egui::vec2(420.0, 440.0),
            );
        }
    }
    let source_ui = if window {
        st.windows.first().map(|w| w.id).unwrap_or(st.ui_id)
    } else {
        st.ui_id
    };
    let cut = mode.starts_with("clipboard-cut");
    let folder = mode == "clipboard-folder" || mode.starts_with("clipboard-cut-folder");
    if folder && frame == 785 {
        st.expand_all = Some(true);
        st.reveal = st.selected;
    }
    if !window && matches!(frame, 780 | 781) {
        let to = if folder { st.selected } else { Some(Uuid::from_u128(8001)) };
        if let Some(pos) =
            to.and_then(|to| ctx.data(|data| data.get_temp::<egui::Pos2>(egui::Id::unique(("clipboard_demo_caret", st.ui_id, to)))))
        {
            return vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 780,
                    modifiers: Default::default(),
                },
            ];
        }
    }
    let row =
        |ui_id, item| ctx.data(|data| data.get_temp::<egui::Pos2>(egui::Id::unique(("clipboard_demo_row", ui_id, Uuid::from_u128(item)))));
    let (pos, ctrl) = match frame {
        650 | 651 => (
            row(
                source_ui,
                if folder {
                    8001
                } else if cut {
                    8109
                } else {
                    8100
                },
            ),
            false,
        ),
        665 | 666 if !window && !folder => (row(source_ui, if cut { 8110 } else { 8104 }), true),
        700 | 701 if window => (
            st.windows
                .get(1)
                .and_then(|w| ctx.read_response(focus_id(&w.state)))
                .map(|r| r.rect.center()),
            false,
        ),
        700 | 701 => (row(st.ui_id, if folder { 8300 } else { 8001 }), false),
        _ => (None, false),
    };
    if let Some(pos) = pos {
        let modifiers = egui::Modifiers {
            ctrl,
            command: ctrl,
            ..Default::default()
        };
        return vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: matches!(frame, 650 | 665 | 700),
                modifiers,
            },
        ];
    }
    if frame == 680 {
        return vec![if cut { egui::Event::Cut } else { egui::Event::Copy }];
    }
    if frame == 730 && mode.ends_with("-cancel") {
        return vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
    }
    if !mode.ends_with("-hold")
        && (frame == 730 || frame == 760 && mode == "clipboard-copy")
        && let Some(id) = st.clipboard.first()
    {
        return vec![egui::Event::Paste(id.to_string())];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, epaint::Shape};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    struct Harness {
        ctx: egui::Context,
        world: World,
        st: InventoryUi,
        dual: InventoryUi,
        prefs: InventoryPreferences,
        output: egui::FullOutput,
        time: f64,
        classic: bool,
    }

    impl Harness {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            world.agent_id = id(2);
            world.inventory.root = id(1);
            world.inventory.folders.insert(
                id(1),
                crate::world::inventory::Folder {
                    info: aurora_net::inventory::InvFolder {
                        id: id(1),
                        type_default: 8,
                        ..Default::default()
                    },
                    children: Vec::new(),
                    items: Vec::new(),
                    state: FetchState::Fetched,
                    library: false,
                },
            );
            crate::world::inventory::demo::seed(&mut world.inventory, world.agent_id);
            // Keep the clipboard fixture compact; unrelated outfit links would
            // otherwise fill the viewport before the rows under test.
            let folders = [id(1), id(8000), id(8001), id(8002), id(8003)];
            world.inventory.folders.retain(|id, _| folders.contains(id));
            world.inventory.items.retain(|id, _| (8100..=8113).contains(&id.as_u128()));
            for folder in world.inventory.folders.values_mut() {
                folder.children.retain(|id| folders.contains(id));
                folder.items.retain(|id| (8100..=8113).contains(&id.as_u128()));
            }
            super::super::super::widgets::place_floater(&ctx, "inventory", egui::pos2(900.0, 40.0), egui::vec2(680.0, 950.0));
            let mut harness = Self {
                ctx,
                world,
                st: InventoryUi {
                    expand_all: Some(true),
                    ..Default::default()
                },
                dual: InventoryUi::dual_pane(),
                prefs: InventoryPreferences::default(),
                output: Default::default(),
                time: 0.0,
                classic: true,
            };
            harness.st.show_original(&harness.world.inventory, id(8100));
            harness.st.expand_all = Some(true);
            for _ in 0..4 {
                harness.frame(Vec::new());
            }
            harness
        }

        fn frame(&mut self, mut events: Vec<Event>) -> Vec<InvAction> {
            if let Some(modifiers) = events.iter().find_map(|event| match event {
                Event::Key {
                    key: egui::Key::ArrowDown | egui::Key::ArrowUp,
                    modifiers,
                    ..
                } => Some(*modifiers),
                _ => None,
            }) {
                events.insert(0, Event::ModifiersChanged(modifiers));
            }
            self.st.clipboard_input(&events);
            self.time += 0.3;
            let mut actions = Vec::new();
            self.output = headless_output(self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                    events,
                    time: Some(self.time),
                    ..Default::default()
                },
                |ui| {
                    // the interface's frame starts here: Ctrl+W goes to the
                    // window in front
                    super::super::super::close_key::begin(ui.ctx());
                    actions = show(
                        ui.ctx(),
                        &crate::theme::Theme::default().palette(),
                        &Icons::default(),
                        &mut self.world,
                        &mut self.st,
                        self.prefs.dual_panel.then_some(&mut self.dual),
                        &mut self.prefs,
                        &mut true,
                        false,
                        &Default::default(),
                        &Default::default(),
                        &Default::default(),
                        &Default::default(),
                        self.classic,
                    );
                },
            ));
            self.st.clipboard_output(&self.output.platform_output.commands);
            actions
        }

        fn row(&self, item: Uuid) -> Pos2 {
            self.row_in(item, "inventory")
        }

        fn row_in(&self, item: Uuid, window: &str) -> Pos2 {
            fn position(shape: &Shape, label: &str) -> Option<Pos2> {
                match shape {
                    Shape::Text(t) if t.galley.text().starts_with(label) => Some(t.pos + egui::vec2(4.0, 4.0)),
                    Shape::Vec(shapes) => shapes.iter().find_map(|shape| position(shape, label)),
                    _ => None,
                }
            }
            let label = if self.world.inventory.folders.contains_key(&item) {
                folder_name(&self.world.inventory, item)
            } else {
                rules::name(&self.world.inventory, item)
            };
            let rect = self
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique(window)))
                .expect("inventory window");
            let state = self
                .st
                .windows
                .iter()
                .find(|w| window == format!("inventory_{}", w.id))
                .map_or(&self.st, |w| &*w.state);
            let list = self.ctx.read_response(focus_id(state)).expect("inventory list").rect;
            let row = self
                .ctx
                .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", state.ui_id, item))))
                .expect("drawn row");
            self.output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| {
                    position(&shape.shape, &label)
                        .filter(|pos| rect.contains(*pos) && list.contains(*pos) && row.contains(*pos) && shape.clip_rect.contains(*pos))
                })
                .unwrap_or_else(|| panic!("missing visible row: {label}"))
        }

        fn click(&mut self, pos: Pos2, modifiers: egui::Modifiers) -> Vec<InvAction> {
            let mut actions = Vec::new();
            for pressed in [true, false] {
                actions.extend(self.frame(vec![
                    Event::ModifiersChanged(modifiers),
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ]));
            }
            actions
        }

        fn select(&mut self, item: Uuid, ctrl: bool) {
            self.click(
                self.row(item),
                egui::Modifiers {
                    ctrl,
                    command: ctrl,
                    ..Default::default()
                },
            );
        }

        fn paste(&mut self) -> Vec<InvAction> {
            self.frame(vec![Event::Paste(self.st.clipboard[0].to_string())])
        }

        fn text(&self, label: &str) -> egui::Rect {
            fn rect(shape: &Shape, label: &str) -> Option<egui::Rect> {
                match shape {
                    Shape::Text(t) if t.galley.text() == label => Some(t.galley.rect.translate(t.pos.to_vec2())),
                    Shape::Vec(shapes) => shapes.iter().find_map(|shape| rect(shape, label)),
                    _ => None,
                }
            }
            self.output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| rect(&shape.shape, label))
                .expect("visible label")
        }

        fn trash_button(&self, ui_id: Uuid) -> egui::Rect {
            self.ctx
                .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("inventory_delete_button", ui_id))))
                .expect("trash button")
        }

        fn row_face(&self, item: Uuid) -> Option<egui::Color32> {
            let row = self
                .ctx
                .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", self.st.ui_id, item))))
                .expect("drawn row");
            fn face(shape: &Shape, row: egui::Rect) -> Option<egui::Color32> {
                match shape {
                    Shape::Rect(rect)
                        if rect.rect.contains(row.center())
                            && rect.rect.height() <= row.height() + 4.0
                            && rect.rect.width() >= row.width() * 0.8
                            && rect.fill.a() > 0 =>
                    {
                        Some(rect.fill)
                    }
                    Shape::Vec(shapes) => shapes.iter().rev().find_map(|shape| face(shape, row)),
                    _ => None,
                }
            }
            self.output
                .shapes
                .iter()
                .rev()
                .filter(|shape| shape.clip_rect.contains(row.center()))
                .find_map(|shape| face(&shape.shape, row))
        }

        fn add_trash(&mut self) -> Uuid {
            let trash = id(8020);
            let mut folder = self.world.inventory.folders[&id(8001)].clone();
            folder.info.id = trash;
            folder.info.parent = id(1);
            folder.info.name = "Trash".into();
            folder.info.type_default = 14;
            folder.children.clear();
            folder.items.clear();
            self.world.inventory.folders.insert(trash, folder);
            self.world.inventory.folders.get_mut(&id(1)).expect("root").children.push(trash);
            self.world.inventory.generation += 1;
            trash
        }
    }

    fn delete_key(modifiers: egui::Modifiers) -> Event {
        Event::Key {
            key: egui::Key::Delete,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// The Purge shortcut's default key: Shift+Delete, or Cmd+Option+Backspace
    /// on a Mac (`keybinds`).
    fn purge_key(pressed: bool) -> Event {
        let mac = cfg!(target_os = "macos");
        Event::Key {
            key: if mac { egui::Key::Backspace } else { egui::Key::Delete },
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: if mac {
                egui::Modifiers {
                    alt: true,
                    mac_cmd: true,
                    command: true,
                    ..Default::default()
                }
            } else {
                egui::Modifiers::SHIFT
            },
        }
    }

    fn arrow(down: bool, shift: bool) -> Event {
        Event::Key {
            key: if down { egui::Key::ArrowDown } else { egui::Key::ArrowUp },
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers: if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE },
        }
    }

    fn enter_key() -> Event {
        Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn enter_release() -> Event {
        Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn rename_key(key: egui::Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// #4740: a click on the list's empty space selects nothing in every
    /// layout, so New Folder creates in the root; Ctrl keeps the selection.
    #[test]
    fn a_click_on_the_empty_space_selects_nothing_in_every_layout() {
        for (classic, width) in [(true, 680.0), (false, 440.0), (false, 800.0), (false, 1180.0)] {
            for ctrl in [false, true] {
                let mut h = Harness::new();
                h.classic = classic;
                super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(width, 950.0));
                h.st.show_original(&h.world.inventory, id(8100));
                for _ in 0..4 {
                    h.frame(Vec::new());
                }
                h.select(id(8100), false);
                assert_eq!(h.st.selected, Some(id(8100)), "{classic}, {width}");
                // the bottom of the list, below its last row
                let list = h.ctx.read_response(focus_id(&h.st)).expect("inventory list").rect;
                let blank = egui::pos2(list.center().x, list.bottom() - 6.0);
                assert!(
                    blank.y > h.row(id(8100)).y + 40.0,
                    "the click must land below the rows: {classic}, {width}"
                );
                h.click(
                    blank,
                    egui::Modifiers {
                        ctrl,
                        command: ctrl,
                        ..Default::default()
                    },
                );
                if ctrl {
                    assert_eq!(h.st.selected, Some(id(8100)), "Ctrl keeps it: {classic}, {width}");
                } else {
                    assert_eq!(h.st.selected, None, "{classic}, {width}");
                    assert!(h.st.selection.is_empty(), "{classic}, {width}");
                    assert!(h.st.anchor.is_none(), "Shift must not extend a cleared selection");
                }
            }
        }
    }

    #[test]
    fn inventory_rename_returns_navigation_to_the_list_in_every_layout() {
        for (classic, width) in [(true, 680.0), (false, 440.0), (false, 800.0), (false, 1180.0)] {
            for finish in [egui::Key::Enter, egui::Key::Escape] {
                let mut h = Harness::new();
                h.classic = classic;
                super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(width, 950.0));
                h.st.show_original(&h.world.inventory, id(8100));
                for _ in 0..4 {
                    h.frame(Vec::new());
                }
                h.select(id(8100), false);
                h.frame(vec![rename_key(egui::Key::F2)]);
                assert_eq!(h.st.rename.as_ref().map(|edit| edit.id), Some(id(8100)));
                h.frame(vec![Event::Text("Renamed demo object".into())]);
                let actions = h.frame(vec![rename_key(finish)]);
                assert!(h.st.rename.is_none(), "{classic}, {width}, {finish:?}");
                assert_eq!(
                    actions.iter().filter(|a| matches!(a, InvAction::Edit(_))).count(),
                    usize::from(finish == egui::Key::Enter)
                );
                h.frame(Vec::new());
                assert!(
                    h.ctx.memory(|m| m.has_focus(focus_id(&h.st))),
                    "the list keeps focus after {finish:?}"
                );
                h.frame(vec![arrow(true, false)]);
                assert_ne!(
                    h.st.selected,
                    Some(id(8100)),
                    "arrows navigate after {finish:?}, {classic}, {width}"
                );
                assert!(
                    !h.ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)),
                    "the world must not receive the arrow"
                );
            }
        }
    }

    /// #5376: Enter on a selected folder, through a whole frame, in every
    /// layout. The tree folds it open and closed (LLFolderBridge::performAction
    /// "open" toggles a folder in the panel); the explorer goes into it, as a
    /// double-click does.
    #[test]
    fn enter_on_a_selected_folder_acts_in_every_layout() {
        for (classic, width) in [(true, 680.0), (false, 440.0), (false, 800.0), (false, 1180.0)] {
            let explorer = !classic && width > 440.0;
            let mut h = Harness::new();
            h.classic = classic;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(width, 950.0));
            h.st.show_original(&h.world.inventory, id(8100));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            if explorer {
                assert_eq!(h.st.browse, id(8000), "{width}: the explorer shows the item's folder");
                h.select(id(8001), false);
                assert_eq!(h.st.selected, Some(id(8001)), "{width}");
                h.frame(vec![enter_key()]);
                assert_eq!(h.st.browse, id(8001), "{width}: Enter goes into the folder");
                assert!(h.st.selection.is_empty(), "{width}: nothing is selected inside it");
            } else {
                h.select(id(8000), false);
                assert_eq!(h.st.selected, Some(id(8000)), "{classic}, {width}");
                assert!(h.st.plain.is_open(id(8000)), "{classic}, {width}: open to show the item");
                h.frame(vec![enter_key()]);
                assert!(!h.st.plain.is_open(id(8000)), "{classic}, {width}: Enter folds it closed");
                // let go of the key first: egui reads a press of a key still
                // held down as a repeat, which Enter does not act on
                h.frame(vec![enter_release(), enter_key()]);
                assert!(h.st.plain.is_open(id(8000)), "{classic}, {width}: a second Enter opens it");
            }
        }
    }

    #[test]
    fn enter_in_the_legacy_single_folder_window_goes_into_the_folder() {
        let mut h = Harness::new();
        h.classic = true;
        h.st.open_single_folder_window(id(8000));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let name = format!("inventory_{}", h.st.windows.last().expect("single folder window").id);
        h.click(h.row_in(id(8001), &name), egui::Modifiers::NONE);
        let window = &h.st.windows.last().expect("single folder window").state;
        assert!(window.lists_flat());
        assert_eq!(window.selected, Some(id(8001)));
        h.frame(vec![enter_key()]);
        let window = &h.st.windows.last().expect("single folder window").state;
        assert_eq!(window.browse, id(8001), "Enter goes into the folder, as a double-click");
        assert!(window.selection.is_empty(), "nothing is selected inside it");
    }

    /// Ctrl+C then Enter in one frame in the Legacy single folder window: the
    /// copy takes the folder Enter leaves, then Enter goes into it, as in the
    /// explorer.
    #[test]
    fn copy_then_enter_in_the_legacy_single_folder_window() {
        let mut h = Harness::new();
        h.classic = true;
        h.st.open_single_folder_window(id(8000));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let name = format!("inventory_{}", h.st.windows.last().expect("single folder window").id);
        h.click(h.row_in(id(8001), &name), egui::Modifiers::NONE);
        h.frame(vec![Event::Copy, enter_key()]);
        let window = &h.st.windows.last().expect("single folder window").state;
        assert_eq!(window.browse, id(8001), "Enter goes into the folder");
        assert_eq!(window.clipboard, vec![id(8001)], "the copy took the folder first");
    }

    /// Enter then Ctrl+V in one frame in the Legacy single folder window: the
    /// paste goes into the folder Enter went into, as in the explorer.
    #[test]
    fn enter_then_paste_in_the_legacy_single_folder_window() {
        let mut h = Harness::new();
        h.classic = true;
        h.st.open_single_folder_window(id(8000));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let name = format!("inventory_{}", h.st.windows.last().expect("single folder window").id);
        h.click(h.row_in(id(8100), &name), egui::Modifiers::NONE);
        h.frame(vec![Event::Copy]);
        h.frame(Vec::new());
        let window = &h.st.windows.last().expect("single folder window").state;
        assert_eq!(window.clipboard, vec![id(8100)]);
        h.click(h.row_in(id(8001), &name), egui::Modifiers::NONE);
        let actions = h.frame(vec![enter_key(), Event::Paste(id(8100).to_string())]);
        let window = &h.st.windows.last().expect("single folder window").state;
        assert_eq!(window.browse, id(8001), "Enter goes into the folder");
        // a folder window's change comes wrapped for its pane
        let [InvAction::Panel { action, .. }] = &actions[..] else {
            panic!("one change of the window, got {} actions", actions.len())
        };
        let InvAction::Edit(change) = action.as_ref() else {
            panic!("a paste")
        };
        assert!(
            change.copies.len() == 1 && change.copies[0].parent == id(8001),
            "pasted into the folder Enter went into: {:?}",
            change.copies.iter().map(|c| c.parent).collect::<Vec<_>>()
        );
    }

    /// Enter then Ctrl+C in one frame: the copy runs after Enter, on the
    /// selection Enter emptied, and copies nothing.
    #[test]
    fn enter_then_copy_in_the_explorer_copies_nothing() {
        let mut h = explorer_with_two_folders(800.0);
        h.select(id(8001), false);
        h.frame(vec![enter_key(), Event::Copy]);
        h.frame(Vec::new());
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder");
        assert!(h.st.clipboard.is_empty(), "the copy came after Enter: {:?}", h.st.clipboard);
    }

    /// A wearable left selected in the Marketplace Listings, which the
    /// explorer no longer lists, does not stop Enter on the folder it lists:
    /// Firestorm's Marketplace check reads the rows the list shows.
    #[test]
    fn enter_in_the_explorer_skips_an_unlisted_marketplace_wearable() {
        let mut h = explorer_with_two_folders(800.0);
        let listings = crate::world::marketplace::root(&h.world.inventory).expect("the demo's Marketplace Listings");
        let mut wearable = h.world.inventory.items[&id(8100)].clone();
        wearable.id = id(8150);
        wearable.parent = listings;
        wearable.asset_type = 5; // clothing
        h.world.inventory.add_items(vec![wearable]);
        h.world.inventory.generation += 1;
        h.frame(Vec::new());
        assert!(
            super::super::context::listing_wear(&h.world.inventory, id(8150), &mut h.st),
            "the wearable is in the Marketplace Listings"
        );
        h.st.message = Default::default();
        h.st.selection = HashSet::from([id(8150), id(8001)]);
        h.st.selected = Some(id(8001));
        h.ctx.memory_mut(|m| m.request_focus(focus_id(&h.st)));
        h.frame(Vec::new());
        h.frame(vec![enter_key()]);
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder listed: {}", h.st.message);
    }

    /// Delete and Enter in one frame with a confirmation: the Enter is taken
    /// out of the input, not left for what runs after the list.
    #[test]
    fn delete_takes_the_enter_behind_its_confirmation() {
        let mut h = explorer_with_two_folders(800.0);
        h.select(id(8001), false);
        h.frame(vec![delete_key(Default::default()), enter_key()]);
        assert!(matches!(&h.st.dialog, Some(EditDialog::Delete(..))), "Delete asks");
        assert!(
            !h.ctx.input(|i| i.events.iter().any(super::super::keyboard::is_enter)),
            "the Enter is taken"
        );
    }

    /// The Aurora explorer at `width`, listing the right-click tests folder
    /// with a second subfolder (8030) beside `Subfolder` (8001).
    fn explorer_with_two_folders(width: f32) -> Harness {
        let mut h = Harness::new();
        h.classic = false;
        let mut folder = h.world.inventory.folders[&id(8001)].clone();
        folder.info.id = id(8030);
        folder.info.name = "Another folder".into();
        folder.children.clear();
        folder.items.clear();
        h.world.inventory.folders.insert(id(8030), folder);
        h.world
            .inventory
            .folders
            .get_mut(&id(8000))
            .expect("parent")
            .children
            .push(id(8030));
        h.world.inventory.generation += 1;
        super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(width, 950.0));
        h.st.show_original(&h.world.inventory, id(8100));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        assert_eq!(h.st.browse, id(8000), "{width}: the explorer shows the item's folder");
        h
    }

    /// Moves the keyboard's row to `row` with Ctrl+arrow, the selection kept.
    fn ctrl_arrow_to(h: &mut Harness, row: Uuid) {
        let order = super::super::keyboard::shown_order(&h.st).to_vec();
        let at = |id: Uuid| order.iter().position(|listed| *listed == id).expect("listed");
        let from = h.st.focus.or(h.st.selected).expect("a keyboard row");
        let key = if at(row) < at(from) {
            egui::Key::ArrowUp
        } else {
            egui::Key::ArrowDown
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        for _ in 0..order.len() {
            if h.st.focus == Some(row) {
                return;
            }
            for pressed in [true, false] {
                h.frame(vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: ctrl,
                }]);
            }
        }
        assert_eq!(h.st.focus, Some(row), "Ctrl+arrow reaches the row");
    }

    /// Back in the right-click tests folder, Enter let go of.
    fn back_to_the_parent(h: &mut Harness) {
        h.st.browse = id(8000);
        h.frame(vec![enter_release()]);
        h.frame(Vec::new());
    }

    #[test]
    fn enter_goes_into_one_folder_of_several_in_the_explorer() {
        for width in [800.0, 1180.0] {
            let mut h = explorer_with_two_folders(width);
            // the clicked folder, not the one with the larger id
            h.select(id(8030), false);
            h.select(id(8001), true);
            assert_eq!(h.st.selection, HashSet::from([id(8001), id(8030)]), "{width}");
            assert_eq!(h.st.selected, Some(id(8001)), "{width}");
            h.frame(vec![enter_key()]);
            assert_eq!(h.st.browse, id(8001), "{width}: Enter goes into the clicked folder");

            // the keyboard's row, moved by Ctrl+arrow off the clicked one
            back_to_the_parent(&mut h);
            h.select(id(8001), false);
            h.select(id(8030), true);
            assert_eq!(h.st.selected, Some(id(8030)), "{width}");
            let order = super::super::keyboard::shown_order(&h.st).to_vec();
            let at = |folder: Uuid| order.iter().position(|row| *row == folder).expect("listed");
            let key = if at(id(8001)) < at(id(8030)) {
                egui::Key::ArrowUp
            } else {
                egui::Key::ArrowDown
            };
            let ctrl = egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            };
            h.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: ctrl,
            }]);
            assert_eq!(h.st.focus, Some(id(8001)), "{width}: Ctrl+arrow moves the keyboard's row");
            assert_eq!(h.st.selection.len(), 2, "{width}: and keeps the selection");
            h.frame(vec![enter_key()]);
            assert_eq!(h.st.browse, id(8001), "{width}: Enter goes into the keyboard's folder");

            // a folder and a link to another folder: the link shows its
            // folder, selected, as Enter on the link alone does
            back_to_the_parent(&mut h);
            let link = id(8120);
            let original = h.world.inventory.items[&id(8100)].clone();
            h.world.inventory.add_items(vec![aurora_net::inventory::InvItem {
                id: link,
                parent: id(8000),
                name: "Folder link".into(),
                inv_type: 8,
                asset_type: 25,
                asset_id: id(8001),
                ..original
            }]);
            h.world.inventory.generation += 1;
            h.frame(Vec::new());
            h.select(id(8030), false);
            h.select(link, true);
            assert_eq!(h.st.selection, HashSet::from([id(8030), link]), "{width}");
            h.frame(vec![enter_key()]);
            for _ in 0..3 {
                h.frame(Vec::new());
            }
            assert_eq!(h.st.selected, Some(id(8001)), "{width}: the link's folder is selected");
            assert!(h.st.selection.contains(&id(8001)), "{width}");

            // the same two with the keyboard's row on the folder: Enter goes
            // into it and the link stays shut
            back_to_the_parent(&mut h);
            h.select(id(8030), false);
            h.select(link, true);
            ctrl_arrow_to(&mut h, id(8030));
            assert_eq!(h.st.selected, Some(link), "{width}: the link is the clicked row");
            h.frame(vec![enter_key()]);
            for _ in 0..3 {
                h.frame(Vec::new());
            }
            assert_eq!(
                h.st.browse,
                id(8030),
                "{width}: Enter goes into the keyboard's folder, not the link's"
            );

            // the clicked link stands for its folder: with the folder
            // selected too, Enter goes into it; with another link to it, the
            // clicked link shows it
            let second = id(8121);
            let copy = h.world.inventory.items[&link].clone();
            h.world.inventory.add_items(vec![aurora_net::inventory::InvItem {
                id: second,
                name: "Second folder link".into(),
                ..copy
            }]);
            h.world.inventory.generation += 1;
            for also in [id(8001), link] {
                back_to_the_parent(&mut h);
                h.select(id(8030), false);
                h.select(also, true);
                h.select(second, true);
                assert_eq!(h.st.selection.len(), 3, "{width}, {also}");
                assert_eq!(h.st.selected, Some(second), "{width}, {also}");
                h.frame(vec![enter_key()]);
                for _ in 0..3 {
                    h.frame(Vec::new());
                }
                if also == id(8001) {
                    assert_eq!(h.st.browse, id(8001), "{width}: Enter goes into the link's folder");
                } else {
                    assert_eq!(h.st.browse, id(8000), "{width}");
                    assert_eq!(h.st.selected, Some(id(8001)), "{width}: the clicked link shows its folder");
                }
            }
        }
    }

    /// The sidebar changes the explorer's folder and keeps the selection: a
    /// folder selected in the folder left is not listed, and Enter does not
    /// go into it. The sidebar click also takes the keyboard from the list; a
    /// Ctrl+click on the list, which keeps the selection, gives it back, as
    /// `select` does here after `browse` is set.
    #[test]
    fn enter_in_the_explorer_leaves_a_folder_no_longer_listed() {
        let mut h = explorer_with_two_folders(800.0);
        let mut item = h.world.inventory.items[&id(8104)].clone();
        item.parent = id(8001);
        h.world.inventory.server_updated(Vec::new(), vec![item]);
        h.frame(Vec::new());
        h.select(id(8030), false);
        h.st.browse = id(8001);
        h.frame(Vec::new());
        h.frame(Vec::new());
        h.select(id(8104), true);
        assert_eq!(h.st.selection, HashSet::from([id(8030), id(8104)]));
        h.frame(vec![enter_key()]);
        h.frame(Vec::new());
        assert_eq!(h.st.browse, id(8001), "Enter stays in the folder listed");
    }

    /// An item selected in the folder the explorer left (the sidebar keeps
    /// the selection) is not listed, and Enter leaves it shut. The keyboard
    /// is handed back by hand: with real input, after the sidebar click took
    /// it, a Ctrl+click on the list's blank space does that.
    #[test]
    fn enter_in_the_explorer_leaves_an_item_no_longer_listed() {
        let mut h = explorer_with_two_folders(800.0);
        h.select(id(8100), false);
        let listed = h.frame(vec![enter_key()]).len();
        assert!(listed > 0, "Enter on the listed object opens it");
        h.frame(vec![enter_release()]);
        h.st.browse = id(8030);
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert_eq!(h.st.selection, HashSet::from([id(8100)]), "the selection is kept");
        h.ctx.memory_mut(|m| m.request_focus(focus_id(&h.st)));
        h.frame(Vec::new());
        let actions = h.frame(vec![enter_key()]);
        assert!(
            actions.is_empty(),
            "an item the explorer does not list stays shut: {} actions",
            actions.len()
        );
    }

    #[test]
    fn enter_in_the_combination_view_goes_into_a_folder() {
        let mut h = explorer_with_two_folders(800.0);
        h.prefs.explorer.view = super::super::view::ExplorerView::Combination;
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.st.selection = HashSet::from([id(8001)]);
        h.st.selected = Some(id(8001));
        h.ctx.memory_mut(|m| m.request_focus(focus_id(&h.st)));
        h.frame(Vec::new());
        h.frame(vec![enter_key()]);
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder in the Combination view");
    }

    /// Delete and Enter in one frame in the Legacy tree, Delete going ahead
    /// without a confirmation: only the Delete runs, the item does not open.
    #[test]
    fn delete_and_enter_in_the_legacy_tree() {
        let mut h = Harness::new();
        h.classic = true;
        super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(680.0, 950.0));
        h.prefs.confirm_delete = false;
        let mut trash = h.world.inventory.folders[&id(8001)].clone();
        trash.info.id = id(8040);
        trash.info.parent = id(1);
        trash.info.type_default = 14;
        trash.info.name = "Trash".into();
        trash.children.clear();
        trash.items.clear();
        h.world.inventory.folders.insert(id(8040), trash);
        h.world.inventory.folders.get_mut(&id(1)).expect("root").children.push(id(8040));
        h.world.inventory.generation += 1;
        h.st.show_original(&h.world.inventory, id(8100));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.select(id(8100), false);
        let actions = h.frame(vec![delete_key(Default::default()), enter_key()]);
        assert!(
            matches!(&actions[..], [InvAction::Delete(_)]),
            "only the Delete: {} actions",
            actions.len()
        );
    }

    #[test]
    fn enter_in_the_gallery_goes_into_a_selected_folder() {
        use super::super::view::ExplorerView;
        for view in [ExplorerView::Gallery, ExplorerView::Tiles, ExplorerView::Compact] {
            for arrow in [None, Some(egui::Key::ArrowRight)] {
                let mut h = explorer_with_two_folders(800.0);
                h.prefs.explorer.view = view;
                for _ in 0..4 {
                    h.frame(Vec::new());
                }
                h.st.selection = [id(8030)].into_iter().collect();
                h.st.selected = Some(id(8030));
                h.ctx.memory_mut(|m| m.request_focus(focus_id(&h.st)));
                h.frame(Vec::new());
                assert!(
                    h.ctx.memory(|m| m.has_focus(focus_id(&h.st))),
                    "{view:?}: the tiles hold the keyboard"
                );
                // an arrow pressed after Enter in the same frame does not move
                // the tile Enter opens
                h.frame([Some(enter_key()), arrow.map(key)].into_iter().flatten().collect());
                h.frame(Vec::new());
                assert_eq!(h.st.browse, id(8030), "{view:?}, {arrow:?}: Enter goes into the folder selected");
            }
        }
    }

    fn ctrl(key: egui::Key) -> Event {
        key_with(
            key,
            egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
        )
    }

    fn key_with(key: egui::Key, modifiers: egui::Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// The selection keys run while the list draws, the explorer's tabs,
    /// history and toolbar keys before it, all before Enter: every key
    /// pressed after Enter in the same frame is dropped, so Enter goes into
    /// the folder selected when it was pressed and opens nothing else. A
    /// paste after it still lands in that folder
    /// (`enter_in_the_explorer_keeps_delete_and_paste_in_order`).
    #[test]
    fn keys_after_enter_leave_its_folder_in_the_explorer() {
        let shift = egui::Modifiers::SHIFT;
        let mut keys = vec![
            key(egui::Key::ArrowUp),
            key(egui::Key::ArrowDown),
            key_with(egui::Key::ArrowUp, shift),
            key_with(egui::Key::ArrowDown, shift),
            key(egui::Key::Home),
            key(egui::Key::End),
            key(egui::Key::PageUp),
            key(egui::Key::PageDown),
            key_with(egui::Key::Home, shift),
            key_with(egui::Key::End, shift),
            key_with(egui::Key::PageUp, shift),
            key_with(egui::Key::PageDown, shift),
            Event::Text("a".into()),
            Event::Ime(egui::ImeEvent::Commit("a".into())),
            ctrl(egui::Key::A),
            // a new tab, which Enter would act in; the path field, which
            // would take the keyboard and the Enter
            ctrl(egui::Key::T),
            ctrl(egui::Key::L),
            // Invert Selection
            key_with(
                egui::Key::A,
                egui::Modifiers {
                    ctrl: true,
                    command: true,
                    shift: true,
                    ..Default::default()
                },
            ),
        ];
        if !cfg!(target_os = "macos") {
            // Ctrl+Space toggles the row; Backspace and Alt+Up go up and
            // select the folder left (`aurora::history`); F3 gives the
            // search field the keyboard
            keys.extend([
                key(egui::Key::F3),
                ctrl(egui::Key::Space),
                key(egui::Key::Backspace),
                key_with(egui::Key::ArrowUp, egui::Modifiers::ALT),
            ]);
        }
        for after in keys {
            let mut h = explorer_with_two_folders(800.0);
            h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
            let mut actions = h.frame(vec![enter_key(), after.clone()]);
            actions.extend(h.frame(Vec::new()));
            assert_eq!(h.st.browse, id(8001), "{after:?}: Enter goes into the folder it was pressed on");
            assert!(actions.is_empty(), "{after:?}: nothing else opens: {} actions", actions.len());
            assert!(h.st.tabs.len() < 2, "{after:?}: no tab opens");
        }
        // Ctrl+arrow moves the keyboard's row, which Enter reads when it is
        // selected: with both folders selected, Ctrl+Up after Enter would
        // move it onto the folder above
        let mut h = explorer_with_two_folders(800.0);
        h.click(h.row_in(id(8030), "inventory"), egui::Modifiers::NONE);
        h.click(
            h.row_in(id(8001), "inventory"),
            egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
        );
        assert_eq!(h.st.selection, HashSet::from([id(8001), id(8030)]));
        h.frame(vec![enter_key(), ctrl(egui::Key::ArrowUp)]);
        h.frame(Vec::new());
        assert_eq!(h.st.browse, id(8001), "Ctrl+Up: Enter goes into the folder it was pressed on");
    }

    /// A Tab or Shift+Tab after Enter in a single list is dropped with the
    /// frame's other keys, egui's focus move included (it reads it when the
    /// frame begins): Enter goes into the folder and the list keeps the
    /// keyboard. Before, the Tab gave the next widget the keyboard first and
    /// Enter was lost.
    #[test]
    fn a_tab_after_enter_in_a_single_list_keeps_the_keyboard() {
        for tab in [key(egui::Key::Tab), key_with(egui::Key::Tab, egui::Modifiers::SHIFT)] {
            let mut h = explorer_with_two_folders(800.0);
            h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
            let mut actions = h.frame(vec![enter_key(), tab.clone()]);
            actions.extend(h.frame(Vec::new()));
            assert_eq!(h.st.browse, id(8001), "{tab:?}: Enter goes into the folder");
            assert!(
                h.ctx.memory(|m| m.has_focus(focus_id(&h.st))),
                "{tab:?}: the list keeps the keyboard"
            );
            assert!(actions.is_empty(), "{tab:?}: nothing else opens: {} actions", actions.len());
        }
    }

    /// The letters typed before Enter named a row of the folder it leaves:
    /// they do not carry into the folder it goes into, where Firestorm's
    /// folder view starts afresh.
    #[test]
    fn enter_into_a_folder_starts_a_new_type_ahead() {
        let mut h = explorer_with_two_folders(800.0);
        h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
        h.frame(vec![Event::Text("x".into())]);
        assert_eq!(h.st.type_ahead.text(), "x", "the letter counts");
        h.frame(vec![enter_key()]);
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder");
        assert!(h.st.type_ahead.text().is_empty(), "and starts a new prefix");
    }

    /// The same in the Legacy single folder window, which handles Enter after
    /// its list too (`shortcuts`).
    #[test]
    fn an_arrow_after_enter_leaves_its_folder_in_the_legacy_single_folder_window() {
        for after in [key(egui::Key::ArrowUp), key(egui::Key::ArrowDown)] {
            // a folder above the one selected, for Up to move to
            let mut h = explorer_with_two_folders(800.0);
            h.classic = true;
            h.st.open_single_folder_window(id(8000));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            let name = format!("inventory_{}", h.st.windows.last().expect("single folder window").id);
            h.click(h.row_in(id(8001), &name), egui::Modifiers::NONE);
            h.frame(vec![enter_key(), after.clone()]);
            h.frame(Vec::new());
            let window = &h.st.windows.last().expect("single folder window").state;
            assert_eq!(window.browse, id(8001), "{after:?}: Enter goes into the folder it was pressed on");
        }
    }

    /// A Delete in the frame cancels its Enter (`keyboard::settle_enter`), so
    /// the keys between them are kept: Delete asks for the rows they moved
    /// to, as it does with no Enter.
    #[test]
    fn a_delete_after_enter_asks_for_the_rows_the_keys_moved_to() {
        for start in [8001, 8100] {
            for between in [key(egui::Key::ArrowDown), key(egui::Key::End), ctrl(egui::Key::A)] {
                let asked = |enter: bool| {
                    let mut h = explorer_with_two_folders(800.0);
                    h.click(h.row_in(id(start), "inventory"), egui::Modifiers::NONE);
                    let mut events = if enter { vec![enter_key()] } else { Vec::new() };
                    events.extend([between.clone(), delete_key(Default::default())]);
                    h.frame(events);
                    assert_eq!(h.st.browse, id(8000), "{start} {between:?}: Delete drops the Enter");
                    match &h.st.dialog {
                        Some(EditDialog::Delete(ids, _)) => ids.clone(),
                        _ => panic!("{start} {between:?}: Delete asks"),
                    }
                };
                let without = asked(false);
                assert!(
                    !without.contains(&id(start)) || without.len() > 1,
                    "{start} {between:?}: the key moves"
                );
                assert_eq!(
                    asked(true),
                    without,
                    "{start} {between:?}: Delete asks for the rows the key moved to"
                );
            }
        }
    }

    /// Ctrl+W is taken before the window draws: with Enter in its frame, it
    /// closes the tab shown and cancels that Enter, which would otherwise
    /// open the folder selected in the tab shown next.
    #[test]
    fn ctrl_w_after_enter_closes_the_tab_and_opens_nothing() {
        let mut h = explorer_with_two_folders(800.0);
        h.click(h.row_in(id(8030), "inventory"), egui::Modifiers::NONE);
        h.frame(vec![ctrl(egui::Key::T)]);
        assert_eq!(h.st.tabs.len(), 2, "Ctrl+T opens a tab on the same folder");
        h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
        let mut actions = h.frame(vec![enter_key(), ctrl(egui::Key::W)]);
        actions.extend(h.frame(Vec::new()));
        assert!(h.st.tabs.len() < 2, "Ctrl+W closes the tab");
        assert_eq!(h.st.browse, id(8000), "nothing is entered in the tab shown next");
        assert_eq!(h.st.selection, HashSet::from([id(8030)]), "its selection is kept");
        assert!(actions.is_empty(), "nothing opens: {} actions", actions.len());
    }

    /// The list's commands act after Enter, on the folder it went into: one
    /// anywhere in Enter's frame cancels that Enter, and acts where it was
    /// pressed, as it does with no Enter.
    #[test]
    fn a_command_in_the_frame_of_enter_cancels_it() {
        let new_folder = key_with(
            egui::Key::N,
            egui::Modifiers {
                ctrl: true,
                command: true,
                shift: true,
                ..Default::default()
            },
        );
        let parent = |actions: &[InvAction]| {
            actions.iter().find_map(|action| match action {
                InvAction::Edit(change) => change.operations.iter().find_map(|operation| match operation {
                    aurora_net::inventory::operations::Operation::Folder { parent, .. } => Some(*parent),
                    _ => None,
                }),
                _ => None,
            })
        };
        let created = |events: Vec<Event>| {
            let mut h = explorer_with_two_folders(800.0);
            h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
            let actions = h.frame(events);
            assert_eq!(h.st.browse, id(8000), "New Folder cancels the Enter");
            parent(&actions).expect("a new folder")
        };
        let alone = created(vec![new_folder.clone()]);
        assert_eq!(created(vec![new_folder.clone(), enter_key()]), alone, "New Folder then Enter");
        assert_eq!(created(vec![enter_key(), new_folder]), alone, "Enter then New Folder");
        // Alt+Enter: a press of Enter, which egui reads as a repeat unless it
        // is let go of before the plain one
        let properties = key_with(egui::Key::Enter, egui::Modifiers::ALT);
        for events in [
            vec![properties.clone(), enter_release(), enter_key()],
            vec![enter_key(), enter_release(), properties],
        ] {
            let mut h = explorer_with_two_folders(800.0);
            h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
            h.frame(events.clone());
            assert_eq!(h.st.browse, id(8000), "{events:?}: Properties cancels the Enter");
            assert!(
                h.st.windows
                    .iter()
                    .any(|window| matches!(window.state.dialog, Some(EditDialog::Properties(item)) if item == id(8001))),
                "{events:?}: the folder's properties open"
            );
        }
    }

    /// A mouse button pressed or let go of after Enter cannot be held back
    /// (egui reads it as the pointer's state, while the list draws, and a
    /// row is selected when the button is let go of): it cancels that Enter,
    /// and the click selects as it does with no Enter. The button pressed
    /// in the frame before and let go of after Enter, too.
    #[test]
    fn a_click_after_enter_cancels_it() {
        for pressed_before in [false, true] {
            let mut h = explorer_with_two_folders(800.0);
            h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
            let pos = h.row_in(id(8030), "inventory");
            let button = |pressed| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let mut actions = if pressed_before {
                h.frame(vec![Event::PointerMoved(pos), button(true)]);
                h.frame(vec![enter_key(), button(false)])
            } else {
                let mut actions = h.frame(vec![enter_key(), Event::PointerMoved(pos), button(true)]);
                actions.extend(h.frame(vec![button(false)]));
                actions
            };
            actions.extend(h.frame(Vec::new()));
            assert_eq!(h.st.browse, id(8000), "{pressed_before}: the click cancels the Enter");
            assert_eq!(h.st.selected, Some(id(8030)), "{pressed_before}: and selects");
            assert!(actions.is_empty(), "{pressed_before}: nothing opens: {} actions", actions.len());
        }
    }

    /// The split view gives the keyboard to the other pane on Tab, before
    /// either pane draws: a Tab after Enter in its frame is dropped and Enter
    /// goes into the folder of the pane it was pressed in, where a Tab
    /// before Enter gives the keyboard, and that Enter, to the other pane.
    #[test]
    fn a_tab_after_enter_leaves_it_in_its_pane() {
        for tab_first in [false, true] {
            let mut h = explorer_with_two_folders(800.0);
            h.prefs.dual_panel = true;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(1400.0, 950.0));
            h.dual.show_original(&h.world.inventory, id(8100));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            let row = |h: &Harness, pane: Uuid, item: Uuid| {
                h.ctx
                    .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", pane, item))))
                    .expect("a row of the pane")
                    .left_center()
                    + egui::vec2(80.0, 0.0)
            };
            h.click(row(&h, h.dual.ui_id, id(8030)), egui::Modifiers::NONE);
            h.click(row(&h, h.st.ui_id, id(8001)), egui::Modifiers::NONE);
            // egui locks Tab to a list from its second frame with the keyboard
            h.frame(Vec::new());
            assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))), "the left pane has the keyboard");
            assert_eq!((h.st.browse, h.dual.browse), (id(8000), id(8000)), "both panes list the folder");
            let events = if tab_first {
                vec![key(egui::Key::Tab), enter_key()]
            } else {
                vec![enter_key(), key(egui::Key::Tab)]
            };
            h.frame(events);
            h.frame(Vec::new());
            if tab_first {
                assert_eq!(h.st.browse, id(8000), "Tab then Enter: the left pane stays");
                assert_eq!(h.dual.browse, id(8030), "and Enter goes into the right pane's folder");
            } else {
                assert_eq!(h.st.browse, id(8001), "Enter then Tab: Enter goes into the left pane's folder");
                assert_eq!(h.dual.browse, id(8000), "and not the right pane's");
                assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))), "the Tab is dropped");
            }
        }
    }

    /// Ctrl+W in the additional window, as in the main one: it closes the
    /// tab shown and cancels that frame's Enter.
    #[test]
    fn ctrl_w_after_enter_in_the_additional_window_opens_nothing() {
        let mut h = explorer_with_two_folders(800.0);
        h.st.toggle_additional_window(&h.ctx);
        let name = super::super::floater_id(super::super::ADDITIONAL_WINDOW);
        super::super::super::widgets::place_floater(&h.ctx, &name, egui::pos2(100.0, 40.0), egui::vec2(800.0, 950.0));
        fn window(h: &mut Harness) -> &mut InventoryUi {
            &mut h.st.windows.iter_mut().find(|w| w.additional).expect("the additional window").state
        }
        let Harness { st, world, .. } = &mut h;
        let additional = st.windows.iter_mut().find(|w| w.additional).expect("the additional window");
        additional.state.show_original(&world.inventory, id(8100));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        assert_eq!(window(&mut h).browse, id(8000), "the window lists the folder");
        h.click(h.row_in(id(8030), &name), egui::Modifiers::NONE);
        h.frame(vec![ctrl(egui::Key::T)]);
        assert_eq!(window(&mut h).tabs.len(), 2, "Ctrl+T opens a tab on the same folder");
        h.click(h.row_in(id(8001), &name), egui::Modifiers::NONE);
        let mut actions = h.frame(vec![enter_key(), ctrl(egui::Key::W)]);
        actions.extend(h.frame(Vec::new()));
        let w = window(&mut h);
        assert!(w.tabs.len() < 2, "Ctrl+W closes the tab");
        assert_eq!(w.browse, id(8000), "nothing is entered in the tab shown next");
        assert_eq!(w.selection, HashSet::from([id(8030)]), "its selection is kept");
        assert!(actions.is_empty(), "nothing opens: {} actions", actions.len());
    }

    /// A row clicked in the frame of an Enter pressed while the list did not
    /// have the keyboard: the click gives it the keyboard as the list draws,
    /// after Enter was settled, and the clicked folder is only selected.
    #[test]
    fn a_click_that_gives_the_list_the_keyboard_after_enter_cancels_it() {
        let mut h = explorer_with_two_folders(800.0);
        let list = focus_id(&h.st);
        h.ctx.memory_mut(|m| m.surrender_focus(list));
        h.frame(Vec::new());
        assert!(!h.ctx.memory(|m| m.has_focus(list)), "the list does not have the keyboard");
        let pos = h.row_in(id(8030), "inventory");
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut actions = h.frame(vec![Event::PointerMoved(pos), button(true)]);
        actions.extend(h.frame(vec![enter_key(), button(false)]));
        actions.extend(h.frame(Vec::new()));
        assert!(h.ctx.memory(|m| m.has_focus(list)), "the click gives the list the keyboard");
        assert_eq!(h.st.browse, id(8000), "the click cancels the Enter");
        assert_eq!(h.st.selected, Some(id(8030)), "and selects");
        assert!(actions.is_empty(), "nothing opens: {} actions", actions.len());
    }

    /// A paste before Enter waits for that Enter to be settled, also when a
    /// click gives the list the keyboard in its frame: a list command in the
    /// frame then cancels the Enter and runs first, as when the list had the
    /// keyboard, and the paste is skipped behind its edit.
    #[test]
    fn a_paste_before_enter_after_a_click_that_gives_the_keyboard_waits_for_a_command() {
        let new_folder = key_with(
            egui::Key::N,
            egui::Modifiers {
                ctrl: true,
                command: true,
                shift: true,
                ..Default::default()
            },
        );
        // the explorer, and the Legacy single folder window (`shortcuts`)
        for single in [false, true] {
            let mut h = explorer_with_two_folders(800.0);
            h.select(id(8100), false);
            h.frame(vec![Event::Copy]);
            h.frame(Vec::new());
            assert_eq!(h.st.clipboard, vec![id(8100)]);
            let name = if single {
                h.classic = true;
                h.st.open_single_folder_window(id(8000));
                for _ in 0..4 {
                    h.frame(Vec::new());
                }
                format!("inventory_{}", h.st.windows.last().expect("single folder window").id)
            } else {
                "inventory".to_owned()
            };
            let list = |h: &Harness| {
                focus_id(if single {
                    &h.st.windows.last().expect("single folder window").state
                } else {
                    &h.st
                })
            };
            // another widget takes the keyboard, long enough for the list not
            // to take it back (`list_focus`'s restore after a lost frame)
            h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("another widget")));
            for _ in 0..3 {
                h.frame(Vec::new());
            }
            assert!(
                !h.ctx.memory(|m| m.has_focus(list(&h))),
                "{single}: the list does not have the keyboard"
            );
            let pos = h.row_in(id(8001), &name);
            let button = |pressed| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            h.frame(vec![Event::PointerMoved(pos), button(true)]);
            let mut actions = h.frame(vec![
                Event::Paste(id(8100).to_string()),
                enter_key(),
                button(false),
                new_folder.clone(),
            ]);
            actions.extend(h.frame(Vec::new()));
            assert!(
                h.ctx.memory(|m| m.has_focus(list(&h))),
                "{single}: the click gives the list the keyboard"
            );
            let browse = if single {
                h.st.windows.last().expect("single folder window").state.browse
            } else {
                h.st.browse
            };
            assert_eq!(browse, id(8000), "{single}: the click and New Folder cancel the Enter");
            // a folder window's change comes wrapped for its pane
            let edits: Vec<_> = actions
                .iter()
                .filter_map(|action| match action {
                    InvAction::Panel { action, .. } => match action.as_ref() {
                        InvAction::Edit(change) => Some(change),
                        _ => None,
                    },
                    InvAction::Edit(change) => Some(change),
                    _ => None,
                })
                .collect();
            let [change] = &edits[..] else {
                panic!("{single}: one edit, got {}", edits.len())
            };
            assert!(change.copies.is_empty(), "{single}: the paste is skipped behind New Folder");
            assert!(
                change
                    .operations
                    .iter()
                    .any(|operation| matches!(operation, aurora_net::inventory::operations::Operation::Folder { .. })),
                "{single}: New Folder runs"
            );
        }
    }

    /// The end of a drag elsewhere (here the window's title) is not a click
    /// on a row: Enter in its frame still goes into the selected folder.
    #[test]
    fn a_drag_that_ends_after_enter_leaves_it() {
        let mut h = explorer_with_two_folders(800.0);
        h.click(h.row_in(id(8001), "inventory"), egui::Modifiers::NONE);
        assert_eq!(h.st.selected, Some(id(8001)));
        let title = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("inventory")))
            .expect("inventory window")
            .left_top()
            + egui::vec2(200.0, 12.0);
        let to = title + egui::vec2(60.0, 30.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![Event::PointerMoved(title), button(title, true)]);
        h.frame(vec![Event::PointerMoved(title + egui::vec2(30.0, 15.0))]);
        h.frame(vec![Event::PointerMoved(to)]);
        assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))), "the list keeps the keyboard");
        h.frame(vec![enter_key(), button(to, false)]);
        h.frame(Vec::new());
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder");
    }

    /// The explorer in split view, a row of each pane clicked (the left one
    /// last, so it has the keyboard) and a frame for egui's Tab lock.
    fn split_view() -> Harness {
        let mut h = explorer_with_two_folders(800.0);
        h.prefs.dual_panel = true;
        super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(1400.0, 950.0));
        h.dual.show_original(&h.world.inventory, id(8100));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.click(split_row(&h, h.dual.ui_id, id(8030)), egui::Modifiers::NONE);
        h.click(split_row(&h, h.st.ui_id, id(8001)), egui::Modifiers::NONE);
        h.frame(Vec::new());
        assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))), "the left pane has the keyboard");
        h
    }

    fn split_row(h: &Harness, pane: Uuid, item: Uuid) -> Pos2 {
        h.ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", pane, item))))
            .expect("a row of the pane")
            .left_center()
            + egui::vec2(80.0, 0.0)
    }

    /// The events `split_tab` leaves for the panes, in a frame of its own.
    fn after_split_tab(h: &mut Harness, events: Vec<Event>) -> Vec<Event> {
        h.time += 0.3;
        let mut left = Vec::new();
        let (st, dual) = (&mut h.st, &mut h.dual);
        h.output = headless_output(h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                events,
                time: Some(h.time),
                ..Default::default()
            },
            |ui| {
                split_tab(ui.ctx(), st, dual);
                left = ui.input(|i| i.events.clone());
            },
        ));
        left
    }

    /// Under a modal the keys are the modal's, the list's layer refusing
    /// them: the split view settles no Enter in the list, as the list itself
    /// does not. egui leaves the keyboard where it was when a modal opens;
    /// the other pane's Delete confirmation, the modal here, takes it, so the
    /// test gives it back to the list.
    #[test]
    fn a_modal_over_the_split_view_keeps_the_keys_after_enter() {
        let mut h = split_view();
        h.dual.dialog = Some(EditDialog::Delete(vec![id(8030)], false));
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert!(h.ctx.memory(|m| m.top_modal_layer()).is_some(), "the confirmation is modal");
        let list = focus_id(&h.st);
        h.ctx.memory_mut(|m| m.request_focus(list));
        let left = after_split_tab(&mut h, vec![enter_key(), key(egui::Key::ArrowDown)]);
        assert_eq!(left, vec![enter_key(), key(egui::Key::ArrowDown)], "nothing is dropped");
    }

    /// A Tab before Enter gives the keyboard, and that Enter, to the other
    /// pane: the keys after it are settled there, where a dialog (not modal)
    /// keeps them, not in the pane the Tab left.
    #[test]
    fn a_tab_before_enter_settles_it_in_the_other_pane() {
        let mut h = split_view();
        h.dual.dialog = Some(EditDialog::Properties(id(8030)));
        h.frame(Vec::new());
        assert!(h.ctx.memory(|m| m.top_modal_layer()).is_none(), "the properties are not modal");
        assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))), "the left pane keeps the keyboard");
        let left = after_split_tab(&mut h, vec![key(egui::Key::Tab), enter_key(), key(egui::Key::ArrowDown)]);
        assert_eq!(left, vec![enter_key(), key(egui::Key::ArrowDown)], "only the Tab is taken");
        assert!(
            h.ctx.memory(|m| m.has_focus(focus_id(&h.dual))),
            "and gives the right pane the keyboard"
        );
    }

    /// Enter, Tab and Ctrl+W in one frame of the split view: Ctrl+W cancels
    /// the Enter, the Tab moves the keyboard to the other pane, as it does
    /// with no Enter, and Ctrl+W closes that pane's tab, or the window when
    /// that pane has one tab; the first pane's tabs stay, two or one.
    #[test]
    fn ctrl_w_after_enter_and_tab_closes_the_other_panes_tab() {
        for (left_tabs, right_tabs) in [(2, 2), (2, 1), (1, 2)] {
            let mut h = split_view();
            // the tab bar shown from a second tab moves the rows: a frame each
            if left_tabs == 2 {
                h.frame(vec![ctrl(egui::Key::T)]);
                h.frame(Vec::new());
            }
            if right_tabs == 2 {
                super::super::aurora::tabs::open(&mut h.dual, &h.prefs, id(8000), true);
                h.frame(Vec::new());
            }
            h.click(split_row(&h, h.st.ui_id, id(8001)), egui::Modifiers::NONE);
            h.frame(Vec::new());
            assert_eq!((h.st.tabs.len(), h.dual.tabs.len()), (left_tabs, right_tabs), "the panes' tabs");
            assert!(
                h.ctx.memory(|m| m.has_focus(focus_id(&h.st))),
                "{left_tabs}/{right_tabs}: the left pane has the keyboard"
            );
            let mut actions = h.frame(vec![enter_key(), key(egui::Key::Tab), ctrl(egui::Key::W)]);
            actions.extend(h.frame(Vec::new()));
            assert_eq!(
                (h.st.tabs.len(), h.dual.tabs.len()),
                (left_tabs, 1),
                "{left_tabs}/{right_tabs}: the left pane's tabs stay, Ctrl+W closes a right pane's tab or the window"
            );
            // a closed window opens again in the harness, its keyboard reset
            if right_tabs == 2 {
                assert!(
                    h.ctx.memory(|m| m.has_focus(focus_id(&h.dual))),
                    "the Tab gives the right pane the keyboard"
                );
            }
            assert_eq!(
                (h.st.browse, h.dual.browse),
                (id(8000), id(8000)),
                "{left_tabs}/{right_tabs}: nothing is entered"
            );
            assert!(
                actions.is_empty(),
                "{left_tabs}/{right_tabs}: nothing opens: {} actions",
                actions.len()
            );
        }
    }

    /// Ctrl+W closing a tab of the split view's focused pane cancels Enter
    /// before the window draws, as in a single list: the other keys of the
    /// frame then act as they are, Ctrl+A on the tab shown next.
    #[test]
    fn ctrl_w_after_enter_in_the_split_view_leaves_the_other_keys() {
        let mut h = split_view();
        h.frame(vec![ctrl(egui::Key::T)]);
        h.frame(Vec::new());
        h.click(split_row(&h, h.st.ui_id, id(8001)), egui::Modifiers::NONE);
        h.frame(Vec::new());
        assert_eq!(h.st.tabs.len(), 2, "two tabs in the left pane");
        let mut actions = h.frame(vec![enter_key(), ctrl(egui::Key::A), ctrl(egui::Key::W)]);
        actions.extend(h.frame(Vec::new()));
        assert_eq!(h.st.tabs.len(), 1, "Ctrl+W closes the tab");
        assert_eq!(h.st.browse, id(8000), "nothing is entered");
        assert!(h.st.selection.len() > 2, "Ctrl+A selects every row: {:?}", h.st.selection);
        assert!(actions.is_empty(), "nothing opens: {} actions", actions.len());
    }

    /// The same rule in the tree, the Legacy one and the explorer's Compact
    /// layout: an arrow after Enter in its frame is dropped, and Enter folds
    /// the folder it was pressed on.
    #[test]
    fn an_arrow_after_enter_leaves_its_folder_in_the_tree() {
        for (classic, width) in [(true, 680.0), (false, 440.0)] {
            let mut h = Harness::new();
            h.classic = classic;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(width, 950.0));
            h.st.show_original(&h.world.inventory, id(8100));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.select(id(8000), false);
            assert!(h.st.plain.is_open(id(8000)), "{classic}, {width}: open to show the item");
            h.frame(vec![enter_key(), key(egui::Key::ArrowDown)]);
            h.frame(Vec::new());
            assert!(
                !h.st.plain.is_open(id(8000)),
                "{classic}, {width}: Enter folds the folder it was pressed on"
            );
            assert_eq!(h.st.selected, Some(id(8000)), "{classic}, {width}: the arrow is dropped");
        }
    }

    /// Ctrl+arrow leaves the keyboard on a row of the Legacy single folder
    /// window's folder; Enter goes into the selected folder and leaves that
    /// row behind, so the next arrow does not select it (nor a Delete then
    /// delete it, unseen).
    #[test]
    fn enter_leaves_the_keyboard_row_behind_in_the_legacy_single_folder_window() {
        let mut h = Harness::new();
        h.classic = true;
        h.st.open_single_folder_window(id(8000));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let name = format!("inventory_{}", h.st.windows.last().expect("single folder window").id);
        h.click(h.row_in(id(8001), &name), egui::Modifiers::NONE);
        let mut release = ctrl(egui::Key::ArrowDown);
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        h.frame(vec![ctrl(egui::Key::ArrowDown)]);
        h.frame(vec![release]);
        let window = &h.st.windows.last().expect("single folder window").state;
        let row = window.focus.expect("Ctrl+arrow moved the keyboard's row");
        assert_ne!(row, id(8001));
        assert_eq!(window.selection, HashSet::from([id(8001)]), "the folder stays selected");
        h.frame(vec![enter_key()]);
        h.frame(vec![enter_release()]);
        let window = &h.st.windows.last().expect("single folder window").state;
        assert_eq!(window.browse, id(8001), "Enter goes into the folder");
        h.frame(vec![key(egui::Key::ArrowDown)]);
        h.frame(Vec::new());
        let window = &h.st.windows.last().expect("single folder window").state;
        assert!(!window.selection.contains(&row), "the row of the folder left is not selected");
        h.frame(vec![delete_key(egui::Modifiers::NONE)]);
        let window = &h.st.windows.last().expect("single folder window").state;
        assert!(window.dialog.is_none(), "nothing selected, nothing to delete");
    }

    /// A clicked item with a folder selected too: Enter goes into the only
    /// folder the selection reaches, and opens the item, as Firestorm's
    /// `doToSelected` "open" does each row.
    #[test]
    fn enter_goes_into_the_only_folder_selected_beside_a_clicked_item() {
        let mut h = explorer_with_two_folders(800.0);
        h.select(id(8001), false);
        h.click(
            h.row_in(id(8100), "inventory"),
            egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
        );
        assert_eq!(h.st.selected, Some(id(8100)), "the item is the clicked row");
        assert_eq!(h.st.selection, HashSet::from([id(8001), id(8100)]));
        let actions = h.frame(vec![enter_key()]);
        h.frame(Vec::new());
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder");
        use crate::world::appearance::Action as Wear;
        assert!(
            matches!(&actions[..], [InvAction::Appearance(Wear::WearItem { item, .. })] if *item == id(8100)),
            "and puts the object on: {} actions",
            actions.len()
        );
    }

    #[test]
    fn enter_in_the_explorer_keeps_delete_and_paste_in_order() {
        let mut h = explorer_with_two_folders(800.0);
        // Delete then Enter in one frame: Delete asks first and Enter waits
        h.select(id(8001), false);
        h.frame(vec![delete_key(Default::default()), enter_key()]);
        assert!(matches!(&h.st.dialog, Some(EditDialog::Delete(ids, _)) if *ids == vec![id(8001)]));
        assert_eq!(h.st.browse, id(8000), "Enter waits behind the confirmation");
        h.st.dialog = None;
        let mut release = delete_key(Default::default());
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        h.frame(vec![release.clone(), enter_release()]);

        // Shift+Delete (Purge, which asks as Delete does out of the Trash) and
        // Enter in one frame: Enter is dropped, and does not empty the
        // selection the purge acts on by going into the folder first
        h.select(id(8001), false);
        h.frame(vec![purge_key(true), enter_key()]);
        assert!(
            matches!(&h.st.dialog, Some(EditDialog::Delete(ids, _)) if *ids == vec![id(8001)]),
            "Shift+Delete asks for the folder"
        );
        assert_eq!(h.st.browse, id(8000), "Enter is dropped behind Shift+Delete");
        h.st.dialog = None;
        h.frame(vec![purge_key(false), enter_release()]);

        // with no confirmation Delete goes ahead, and Enter does not open
        // what is going to the Trash
        h.prefs.confirm_delete = false;
        let mut trash = h.world.inventory.folders[&id(8030)].clone();
        trash.info.id = id(8040);
        trash.info.parent = id(1);
        trash.info.type_default = 14;
        trash.info.name = "Trash".into();
        h.world.inventory.folders.insert(id(8040), trash);
        h.world.inventory.folders.get_mut(&id(1)).expect("root").children.push(id(8040));
        h.world.inventory.generation += 1;
        h.select(id(8100), false);
        let actions = h.frame(vec![delete_key(Default::default()), enter_key()]);
        assert!(
            matches!(&actions[..], [InvAction::Delete(_)]),
            "only the Delete: {} actions, {}",
            actions.len(),
            h.st.message
        );
        h.frame(vec![release.clone(), enter_release()]);

        // a Delete refused (a protected item) drops the Enter of its frame
        // too, which would otherwise run after the explorer's folder is no
        // longer listed
        h.prefs.protected.insert(id(8100));
        h.select(id(8100), false);
        let actions = h.frame(vec![delete_key(Default::default()), enter_key()]);
        assert!(h.st.dialog.is_none(), "nothing to confirm");
        assert!(actions.is_empty(), "nothing opens: {} actions", actions.len());
        h.frame(vec![release, enter_release()]);
        h.prefs.protected.clear();
        h.prefs.confirm_delete = true;

        // Ctrl+C then Enter in one frame: the copy takes the folder Enter
        // leaves, then Enter goes into it
        h.select(id(8001), false);
        h.frame(vec![Event::Copy, enter_key()]);
        h.frame(vec![enter_release()]);
        h.frame(Vec::new());
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder");
        assert_eq!(h.st.clipboard, vec![id(8001)], "the copy took the folder first");
        h.st.browse = id(8000);
        for _ in 0..3 {
            h.frame(Vec::new());
        }

        // Enter then Ctrl+V in one frame: the paste goes into the folder
        // Enter went into
        h.select(id(8100), false);
        h.frame(vec![Event::Copy]);
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert_eq!(h.st.clipboard, vec![id(8100)]);
        h.select(id(8001), false);
        let actions = h.frame(vec![enter_key(), Event::Paste(id(8100).to_string())]);
        assert_eq!(h.st.browse, id(8001));
        let [InvAction::Edit(change)] = &actions[..] else {
            panic!("one paste, got {} actions", actions.len())
        };
        assert!(
            change.copies.len() == 1 && change.copies[0].parent == id(8001),
            "pasted into the subfolder"
        );
    }

    /// Ctrl+V, Ctrl+C and Enter in one frame keep their order: the paste
    /// still finds what was copied before, and the copy after it is skipped
    /// behind the paste's edit, as in every list.
    #[test]
    fn enter_in_the_explorer_keeps_paste_before_copy() {
        let mut h = explorer_with_two_folders(800.0);
        h.select(id(8100), false);
        h.frame(vec![Event::Copy]);
        h.frame(Vec::new());
        h.frame(Vec::new());
        assert_eq!(h.st.clipboard, vec![id(8100)]);
        h.select(id(8001), false);
        let actions = h.frame(vec![Event::Paste(id(8100).to_string()), Event::Copy, enter_key()]);
        let [InvAction::Edit(change)] = &actions[..] else {
            panic!("one paste, got {} actions", actions.len())
        };
        assert!(
            change.copies.len() == 1 && change.copies[0].parent == id(8001),
            "pasted into the selected folder"
        );
        h.frame(vec![enter_release()]);
        h.frame(Vec::new());
        assert_eq!(h.st.browse, id(8001), "Enter goes into the folder");
        assert_eq!(h.st.clipboard, vec![id(8100)], "the copy is skipped behind the paste");
    }

    #[test]
    fn inventory_f2_and_rename_completion_stay_in_the_focused_folder_window() {
        for classic in [true, false] {
            let mut h = Harness::new();
            h.classic = classic;
            h.select(id(8100), false);
            h.st.open_folder_window(id(8000));
            let window = format!("inventory_{}", h.st.windows[0].id);
            super::super::super::widgets::place_floater(&h.ctx, &window, egui::pos2(20.0, 50.0), egui::vec2(600.0, 800.0));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.click(h.row_in(id(8100), &window), Default::default());
            h.frame(vec![rename_key(egui::Key::F2)]);
            assert!(h.st.rename.is_none(), "the first window must not steal F2");
            assert_eq!(h.st.windows[0].state.rename.as_ref().map(|edit| edit.id), Some(id(8100)));
            h.frame(vec![enter_key()]);
            h.frame(Vec::new());
            assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st.windows[0].state))));
            h.frame(vec![arrow(true, false)]);
            assert_ne!(h.st.windows[0].state.selected, Some(id(8100)));
            assert_eq!(h.st.selected, Some(id(8100)));
        }
    }

    #[test]
    fn inventory_f2_uses_the_focused_dual_pane() {
        for classic in [true, false] {
            let mut h = Harness::new();
            h.classic = classic;
            h.prefs.dual_panel = true;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(1400.0, 900.0));
            h.dual.show_original(&h.world.inventory, id(8100));
            h.dual.expand_all = Some(true);
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            let row = h
                .ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", h.dual.ui_id, id(8100)))))
                .expect("right pane row");
            h.click(row.left_center() + egui::vec2(80.0, 0.0), Default::default());
            assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.dual))));
            h.frame(vec![rename_key(egui::Key::F2)]);
            assert!(h.st.rename.is_none());
            assert_eq!(h.dual.rename.as_ref().map(|edit| edit.id), Some(id(8100)));
            h.frame(vec![enter_key()]);
            h.frame(Vec::new());
            h.frame(vec![arrow(true, false)]);
            assert_ne!(h.dual.selected, Some(id(8100)));
            assert_eq!(h.st.selected, Some(id(8100)));
        }
    }

    /// #4570: a Copy or Cut in the right pane of the dual layout reaches
    /// the shared clipboard, so it survives the next frame and pastes in
    /// either pane.
    #[test]
    fn dual_pane_copy_and_cut_reach_the_shared_clipboard() {
        for cut in [false, true] {
            let mut h = Harness::new();
            h.prefs.dual_panel = true;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(1400.0, 900.0));
            h.dual.show_original(&h.world.inventory, id(8100));
            h.dual.expand_all = Some(true);
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            let row = h
                .ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", h.dual.ui_id, id(8100)))))
                .expect("right pane row");
            h.click(row.left_center() + egui::vec2(80.0, 0.0), Default::default());
            assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.dual))));
            assert!(h.st.clipboard.is_empty());
            h.frame(vec![if cut { Event::Cut } else { Event::Copy }]);
            h.frame(Vec::new());
            h.frame(Vec::new());
            assert_eq!(h.st.clipboard, vec![id(8100)], "cut: {cut}");
            assert_eq!(h.st.cut, cut);
            assert_eq!(h.dual.clipboard, vec![id(8100)], "the right pane keeps it too");
            assert_eq!(h.dual.cut, cut);
            assert!(holds_marker(&h.st, &id(8100).to_string()), "Ctrl+V finds its marker");
            h.st.show_original(&h.world.inventory, id(8001));
            h.st.expand_all = Some(true);
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            let dest = h
                .ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", h.st.ui_id, id(8001)))))
                .expect("left destination row");
            h.click(dest.left_center() + egui::vec2(80.0, 0.0), Default::default());
            assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))));
            let actions = h.paste();
            let [InvAction::Edit(change)] = &actions[..] else {
                panic!("one paste in the left pane")
            };
            if cut {
                assert!(change.copies.is_empty());
                assert!(
                    matches!(&change.operations[..], [aurora_net::inventory::operations::Operation::Patch { id: item, folder: false, body }] if *item == id(8100) && body["parent_id"].as_uuid() == id(8001))
                );
            } else {
                assert!(change.copies.len() == 1 && change.copies[0].parent == id(8001));
            }
        }
    }

    /// Issue #4765: a fetched empty folder has no caret, and a double-click
    /// on it selects it without opening it, in both window styles; a folder
    /// with contents still folds on a double-click.
    #[test]
    fn a_double_click_leaves_an_empty_folder_shut_in_both_styles() {
        let shown = |h: &Harness, n| h.st.plain.rows.iter().find(|row| row.id == id(n)).map(|row| row.kind);
        for (classic, width) in [(true, 680.0), (false, 440.0)] {
            let mut h = Harness::new();
            h.classic = classic;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(width, 950.0));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            let empty = &h.world.inventory.folders[&id(8001)];
            assert!(empty.state == FetchState::Fetched && empty.children.is_empty() && empty.items.is_empty());
            assert!(h.st.plain.is_open(id(8001)), "{classic}: Expand all left it open");
            let leaf = rows::Kind::Folder {
                open: false,
                branches: false,
            };
            assert_eq!(shown(&h, 8001), Some(leaf), "{classic}: shown shut, without a caret");
            let double_click = |h: &mut Harness, pos: Pos2| {
                let press = |pressed| Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                h.frame(vec![Event::PointerMoved(pos), press(true), press(false), press(true), press(false)]);
                h.frame(Vec::new());
            };
            h.st.plain.set_open(id(8001), false);
            h.frame(Vec::new());
            let pos = h.row(id(8001));
            double_click(&mut h, pos);
            assert_eq!(h.st.selected, Some(id(8001)), "{classic}: the double-click reached the row");
            assert!(!h.st.plain.is_open(id(8001)), "{classic}: not even left open for later");
            assert_eq!(shown(&h, 8001), Some(leaf), "{classic}: still shut");
            assert!(
                !h.st
                    .plain
                    .rows
                    .iter()
                    .any(|row| row.id == id(8001) && row.kind == rows::Kind::Empty),
                "{classic}: no Empty line"
            );
            assert!(!h.st.visible.is_empty());
            let pos = h.row(id(8000));
            double_click(&mut h, pos);
            assert_eq!(
                shown(&h, 8000),
                Some(rows::Kind::Folder {
                    open: false,
                    branches: true
                }),
                "{classic}: a folder with contents folds"
            );
            if classic {
                // the Legacy-style single folder window lists 8000 flat:
                // there an empty folder is gone into, as any other
                h.st.open_single_folder_window(id(8000));
                for _ in 0..4 {
                    h.frame(Vec::new());
                }
                let window = h.st.windows.last().expect("single folder window");
                assert!(window.state.lists_flat());
                let name = format!("inventory_{}", window.id);
                let pos = h.row_in(id(8001), &name);
                double_click(&mut h, pos);
                let window = h.st.windows.last().expect("single folder window");
                assert_eq!(window.state.browse, id(8001), "the empty folder is gone into");
            }
        }
    }

    #[test]
    fn enter_on_the_selected_inventory_object_opens_it_like_a_double_click() {
        use crate::world::appearance::Action as Wear;
        let mut h = Harness::new();
        h.select(id(8100), false);
        let actions = h.frame(vec![enter_key()]);
        assert!(
            matches!(&actions[..], [InvAction::Appearance(Wear::WearItem { item, replace: true, point: 0 })] if *item == id(8100)),
            "Enter puts the object on, got {} actions",
            actions.len()
        );
    }

    #[test]
    fn inventory_keyboard_extends_shrinks_and_copies_in_every_layout() {
        for (classic, width) in [(true, 680.0), (false, 440.0), (false, 800.0), (false, 1180.0)] {
            let mut h = Harness::new();
            h.classic = classic;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(10.0, 40.0), egui::vec2(width, 950.0));
            h.st.show_original(&h.world.inventory, id(8100));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            let order = if !classic && width >= 800.0 {
                &h.st.flat.order
            } else {
                &h.st.plain.order
            };
            let siblings: Vec<_> = order
                .iter()
                .copied()
                .filter(|row| h.world.inventory.items.contains_key(row))
                .collect();
            let [first, second, third, ..] = siblings[..] else {
                panic!("three item rows")
            };
            h.select(first, false);
            assert!(
                h.ctx.memory(|m| m.has_focus(focus_id(&h.st))),
                "the clicked row gives the list focus"
            );
            assert!(!h.ctx.text_edit_focused(), "the list is not a text field");
            assert!(!egui::Popup::is_any_open(&h.ctx), "no popup takes the arrows");
            let before = h.row(first);
            h.frame(vec![arrow(true, true), arrow(true, true)]);
            assert_eq!(h.st.selected, Some(third), "{classic}, {width}");
            assert_eq!(h.st.selection, HashSet::from([first, second, third]));
            assert_eq!(
                h.row(first),
                before,
                "visible rows stay in place when using the arrows ({classic}, {width})"
            );
            h.frame(vec![arrow(false, true)]);
            assert_eq!(h.st.selected, Some(second));
            assert_eq!(h.st.selection, HashSet::from([first, second]));
            h.frame(vec![Event::Copy]);
            assert_eq!(h.st.clipboard.iter().copied().collect::<HashSet<_>>(), h.st.selection);
            h.frame(vec![arrow(false, false)]);
            assert_eq!(h.st.selected, Some(first));
            assert_eq!(h.st.selection, HashSet::from([first]));
            h.select(third, true);
            h.frame(vec![arrow(false, true)]);
            assert_eq!(
                h.st.selection,
                HashSet::from([second, third]),
                "keyboard restarts at the last Ctrl-click"
            );
        }
    }

    #[test]
    fn inventory_keyboard_scrolls_filtered_virtual_rows_and_keeps_text_focus() {
        let mut h = Harness::new();
        let original = h.world.inventory.items[&id(8100)].clone();
        h.world.inventory.add_items(
            (0..90)
                .map(|n| aurora_net::inventory::InvItem {
                    id: id(20_000 + n),
                    name: format!("Keyboard {n:03}"),
                    ..original.clone()
                })
                .collect(),
        );
        h.st.search = "Keyboard".into();
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.select(id(20_000), false);
        h.frame((0..60).map(|_| arrow(true, true)).collect());
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        assert_eq!(h.st.selected, Some(id(20_060)));
        assert_eq!(h.st.selection.len(), 61);
        h.row(id(20_060)); // The active row is actually drawn inside the viewport.
        h.st.begin_rename(&h.world.inventory, id(20_060));
        h.frame(Vec::new());
        assert!(h.ctx.text_edit_focused());
        h.frame(vec![arrow(false, true)]);
        assert_eq!(h.st.selection, HashSet::from([id(20_060)]));
        h.st.rename = None;
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("other_field")));
        h.frame(vec![arrow(false, true)]);
        assert_eq!(h.st.selected, Some(id(20_060)));
        h.st.show_original(&h.world.inventory, id(20_000));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.select(id(20_000), false);
        h.frame((0..60).map(|_| arrow(true, true)).collect());
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        assert_eq!(h.st.selected, Some(id(20_060)));
        assert_eq!(h.st.selection.len(), 61);
        h.row(id(20_060)); // The unfiltered tree shares the same minimal scroll.
    }

    #[test]
    fn an_ime_commit_finds_the_row_and_a_click_starts_a_new_prefix() {
        let mut h = Harness::new();
        h.select(id(8100), false);
        h.frame(Vec::new());
        assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))), "the click focused the list");
        // #3889 again: a focus request on every frame interrupted the IME.
        for _ in 0..5 {
            h.frame(Vec::new());
            let ime = h.output.platform_output.ime.expect("the focused list offers composition");
            assert!(!ime.should_interrupt_composition, "the list must leave the IME composing");
        }

        h.frame(vec![Event::Ime(egui::ImeEvent::Preedit {
            text: "でも".into(),
            active_range_chars: Some(0..2),
        })]);
        assert_eq!(h.st.selected, Some(id(8100)), "a preedit does not jump");
        // "demo t" in English: the demo texture's name up to the first
        // letter of its second word, as this PC's catalogue names it (the
        // demo names go through `tr!`: "Texture de démonstration" in French)
        let texture = aurora_i18n::tr!("world-inventory-demo-demo-texture").to_lowercase();
        let prefix = match texture.split_once(' ') {
            Some((first, rest)) => format!("{first} {}", rest.chars().take(1).collect::<String>()),
            None => texture.clone(),
        };
        h.frame(vec![Event::Ime(egui::ImeEvent::Commit(prefix.clone()))]);
        assert_eq!(h.st.selected, Some(id(8104)), "Demo texture");
        assert_eq!(h.st.type_ahead.text(), prefix);
        assert!(h.st.search.is_empty(), "the filter field is untouched");

        // A click on another row starts a new prefix, as LLFolderView::handleMouseDown.
        h.select(id(8100), false);
        assert_eq!(h.st.selected, Some(id(8100)));
        assert!(h.st.type_ahead.text().is_empty());

        // A click on the filter field clears the prefix too (Aurora's choice).
        let field = h.text(aurora_i18n::tr!("ui-inventory-filter-inventory"));
        h.click(field.center(), Default::default());
        assert!(h.st.type_ahead.text().is_empty());
        h.frame(vec![Event::Text("demo s".into())]);
        assert_eq!(h.st.search, "demo s");
        assert!(h.st.type_ahead.text().is_empty(), "the field took the text");
    }

    #[test]
    fn inventory_world_drop_releases_keyboard_without_closing_or_restoring_list_focus() {
        for classic in [false, true] {
            let mut h = Harness::new();
            h.classic = classic;
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.select(id(8100), false);
            assert!(h.ctx.egui_wants_keyboard_input());
            let selection = h.st.selection.clone();
            h.st.release_world_drag_focus(&h.ctx);
            for _ in 0..4 {
                h.frame(Vec::new());
                assert!(!h.ctx.egui_wants_keyboard_input(), "movement keys belong to the scene");
                assert_eq!(h.st.selection, selection);
            }
            assert!(h.ctx.memory(|m| m.area_rect(egui::Id::unique("inventory"))).is_some());
        }
    }

    #[test]
    fn delete_after_inventory_rez_targets_the_world_until_the_inventory_is_clicked_again() {
        use crate::build::{BuildSettings, BuildTool, FLAGS_CREATE_SELECTED, Mods, Tool};
        use aurora_net::{NetCommand, NetEvent, build::BuildCmd};

        for classic in [false, true] {
            let mut h = Harness::new();
            h.classic = classic;
            h.add_trash();
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.select(id(8100), false);
            let folder = h.world.inventory.items[&id(8100)].parent;
            assert!(h.ctx.egui_wants_keyboard_input());

            let mut build = BuildTool::default();
            let mut settings = BuildSettings::default();
            build.open_build(Tool::Create);
            h.st.release_world_drag_focus(&h.ctx);
            build.edit_inventory_rez(&h.world);
            let (handle, mut object) = crate::demo::events()
                .into_iter()
                .find_map(|event| match event {
                    NetEvent::ObjectUpdates { handle, objects } => objects
                        .into_iter()
                        .find(|o| o.pcode == aurora_prim::params::LL_PCODE_VOLUME && o.parent_id == 0)
                        .map(|o| (handle, o)),
                    _ => None,
                })
                .expect("demo world object");
            object.owner_id = h.world.agent_id;
            object.update_flags |= FLAGS_CREATE_SELECTED | crate::ui::context::flags::OBJECT_YOU_OWNER;
            let local_id = object.local_id;
            h.world.objects.upsert(handle, object);
            build.update(&mut h.world, &settings, None, (0.0, 0.0), true, Mods::default());

            assert!(h.frame(vec![delete_key(Default::default())]).is_empty());
            assert!(h.st.dialog.is_none());
            crate::build::ui::shortcuts(&h.ctx, &mut build, &mut h.world, &mut settings);
            assert!(build.out.iter().any(|command| matches!(
                command,
                NetCommand::Build(BuildCmd::DeRez { local_ids, destination, .. })
                    if *local_ids == vec![local_id] && *destination == aurora_net::build::derez::TRASH
            )));
            assert_eq!(h.world.inventory.items[&id(8100)].parent, folder);

            let mut release = delete_key(Default::default());
            if let Event::Key { pressed, .. } = &mut release {
                *pressed = false;
            }
            h.frame(vec![release]);
            h.select(id(8100), false);
            assert!(h.frame(vec![delete_key(Default::default())]).is_empty());
            assert!(matches!(&h.st.dialog, Some(EditDialog::Delete(ids, false)) if *ids == vec![id(8100)]));
        }
    }

    #[test]
    fn inventory_keyboard_uses_only_the_focused_folder_window() {
        let mut h = Harness::new();
        h.st.open_folder_window(id(8000));
        let window = h.st.windows[0].id;
        super::super::super::widgets::place_floater(
            &h.ctx,
            &format!("inventory_{window}"),
            egui::pos2(20.0, 50.0),
            egui::vec2(600.0, 800.0),
        );
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let order = &h.st.windows[0].state.plain.order;
        let siblings: Vec<_> = order
            .iter()
            .copied()
            .filter(|row| h.world.inventory.items.contains_key(row))
            .collect();
        let first = siblings[0];
        let second = siblings[1];
        let main = h.st.selection.clone();
        h.click(h.row_in(first, &format!("inventory_{window}")), Default::default());
        h.frame(vec![arrow(true, true)]);
        assert_eq!(h.st.windows[0].state.selection, HashSet::from([first, second]));
        assert_eq!(h.st.selection, main);
        h.st.windows[0].state.dialog = Some(EditDialog::Delete(vec![first], false));
        h.frame(vec![arrow(true, true)]);
        assert_eq!(h.st.windows[0].state.selection, HashSet::from([first, second]));
    }

    #[test]
    fn received_delete_key_in_both_layouts_and_classic_trash_button_submit_confirmed_moves() {
        for (classic, button) in [(false, false), (true, false), (true, true)] {
            let mut h = Harness::new();
            h.classic = classic;
            let trash = h.add_trash();
            crate::world::inventory::demo::seed_received(&mut h.world.inventory, h.world.agent_id);
            let received_item = id(8_300_002);
            h.st.show_notified(&h.world.inventory, received_item);
            h.st.expand_all = Some(true);
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.select(received_item, false);
            let actions = if button {
                h.click(h.trash_button(h.st.ui_id).center(), Default::default())
            } else {
                h.frame(vec![delete_key(Default::default())])
            };
            assert!(actions.is_empty(), "confirmation must precede the move");
            assert!(matches!(&h.st.dialog, Some(EditDialog::Delete(ids, false)) if *ids == vec![received_item]));
            h.frame(Vec::new());
            let actions = h.click(h.text(aurora_i18n::tr!("common-delete")).center(), Default::default());
            let [InvAction::Delete(deletion)] = &actions[..] else {
                panic!("confirmed Received deletion must submit one mutation (classic={classic}, button={button})")
            };
            let change = &deletion.change;
            assert!(change.move_only());
            assert_eq!(change.operations.len(), 1);
            rules::demo_mutate(&mut h.world.inventory, h.world.agent_id, change.clone()).expect("delete received item");
            assert_eq!(h.world.inventory.items[&received_item].parent, trash);
            assert_eq!(h.world.inventory.folders[&id(8_300_001)].info.parent, id(8_300_000));
        }
    }

    #[test]
    fn delete_key_confirms_and_moves_selected_folder_with_its_contents_and_no_copy_item() {
        let mut h = Harness::new();
        let trash = h.add_trash();
        let mut child = h.world.inventory.items[&id(8104)].clone();
        child.parent = id(8001);
        h.world.inventory.server_updated(Vec::new(), vec![child]);
        h.st.expand_all = Some(true);
        h.frame(Vec::new());
        h.select(id(8001), false);
        h.select(id(8104), true);
        h.select(id(8109), true);
        assert!(h.frame(vec![delete_key(Default::default())]).is_empty());
        assert!(matches!(&h.st.dialog, Some(EditDialog::Delete(ids, false)) if ids.len() == 3));
        h.frame(Vec::new());
        let actions = h.click(h.text(aurora_i18n::tr!("common-delete")).center(), Default::default());
        let [InvAction::Delete(deletion)] = &actions[..] else {
            panic!("confirmed deletion must submit one mutation")
        };
        let change = &deletion.change;
        assert!(change.move_only());
        assert_eq!(change.operations.len(), 2, "a selected descendant moves with its folder once");
        rules::demo_mutate(&mut h.world.inventory, h.world.agent_id, change.clone()).expect("delete");
        assert_eq!(h.world.inventory.folders[&id(8001)].info.parent, trash);
        assert_eq!(h.world.inventory.items[&id(8104)].parent, id(8001));
        assert_eq!(h.world.inventory.items[&id(8109)].parent, trash);
        assert_eq!(h.world.inventory.items[&id(8100)].parent, id(8000));
    }

    fn key(key: egui::Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn closing_the_delete_confirmation_gives_the_list_its_keyboard_back() {
        // Enter, Escape and Cancel all hand the keyboard back to the list, as
        // the Legacy alert restores the focus it saved; a click on the dimmed
        // world behind the modal answers nothing.
        for close in ["enter", "escape", "cancel"] {
            let mut h = Harness::new();
            h.add_trash();
            h.frame(Vec::new());
            h.select(id(8100), false);
            assert!(h.frame(vec![delete_key(Default::default())]).is_empty());
            assert!(h.st.dialog.is_some(), "{close}: Delete opens the confirmation");
            h.frame(Vec::new());
            assert!(h.click(Pos2::new(4.0, 4.0), Default::default()).is_empty());
            assert!(h.st.dialog.is_some(), "{close}: a click outside the modal keeps it open");
            h.frame(Vec::new());
            let mut actions = match close {
                "enter" => h.frame(vec![key(egui::Key::Enter)]),
                "escape" => h.frame(vec![key(egui::Key::Escape)]),
                _ => h.click(h.text(aurora_i18n::tr!("common-cancel")).center(), Default::default()),
            };
            // modal_keys clicks the default button on the pass after Enter
            actions.extend(h.frame(Vec::new()));
            assert_eq!(actions.len(), usize::from(close == "enter"), "{close}");
            assert!(h.st.dialog.is_none(), "{close}: the confirmation closed");
            h.frame(Vec::new());
            h.frame(Vec::new());
            assert!(
                h.ctx.memory(|m| m.has_focus(focus_id(&h.st))),
                "{close}: the list has the keyboard again"
            );
            if close != "enter" {
                // released first, or egui reports the second press as a repeat
                let release = Event::Key {
                    key: egui::Key::Delete,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Default::default(),
                };
                h.frame(vec![release, delete_key(Default::default())]);
                assert!(h.st.dialog.is_some(), "{close}: Delete reaches the list without a click");
            }
        }
    }

    fn close_inventory_note(h: &mut Harness, item: Uuid, owner: egui::Id) {
        for _ in 0..3 {
            h.frame(Vec::new());
        }
        let document =
            h.st.windows
                .iter()
                .find(|w| w.state.preview == Some(item))
                .expect("the document window");
        assert_eq!(document.state.document_owner, Some(owner));
        let window = super::super::document::preview_window_id(document.state.ui_id, item, 7);
        crate::ui::widgets::close_floater(&h.ctx, &window);
        for _ in 0..6 {
            h.frame(Vec::new());
        }
        assert!(
            h.st.windows.iter().all(|w| w.state.preview != Some(item)),
            "the document window closed"
        );
    }

    fn open_and_close_selected_note(h: &mut Harness, window: &str, owner: egui::Id) {
        let item = id(8103);
        h.click(h.row_in(item, window), Default::default());
        let actions = h.frame(vec![enter_key()]);
        assert!(
            matches!(actions.as_slice(), [InvAction::Preview(selected, Some(origin))] if *selected == item && *origin == owner),
            "Enter should open the notecard from {window}"
        );
        h.st.open_document(&h.ctx, item, 7, Some(owner));
        close_inventory_note(h, item, owner);
        assert!(
            h.ctx.memory(|m| m.has_focus(owner)),
            "the list that opened the document has the keyboard"
        );
        h.frame(vec![key(egui::Key::ArrowDown)]);
    }

    #[test]
    fn closing_a_notecard_gives_the_list_its_keyboard_back() {
        let mut h = Harness::new();
        let owner = focus_id(&h.st);
        open_and_close_selected_note(&mut h, "inventory", owner);
        assert!(
            h.st.selected.is_some_and(|item| item != id(8103)),
            "Down moves the main list selection"
        );
    }

    #[test]
    fn a_document_window_returns_the_keyboard_to_the_list_that_opened_it() {
        let mut h = Harness::new();
        h.st.open_folder_window(id(8000));
        let window = format!("inventory_{}", h.st.windows[0].id);
        super::super::super::widgets::place_floater(&h.ctx, &window, egui::pos2(20.0, 50.0), egui::vec2(600.0, 800.0));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let owner = focus_id(&h.st.windows[0].state);
        assert_ne!(owner, focus_id(&h.st));
        let main_selection = h.st.selected;
        open_and_close_selected_note(&mut h, &window, owner);
        assert!(
            h.st.windows[0].state.selected.is_some_and(|item| item != id(8103)),
            "Down moves the folder selection"
        );
        assert_eq!(h.st.selected, main_selection, "Down leaves the main list alone");
    }

    #[test]
    fn closing_a_notecard_preserves_an_active_inventory_search() {
        let mut h = Harness::new();
        h.st.focus_search = true;
        h.frame(Vec::new());
        let search = h.ctx.memory(|m| m.focused()).expect("the inventory search has focus");
        let owner = focus_id(&h.st);
        assert_ne!(search, owner);
        let item = id(8103);
        h.st.open_document(&h.ctx, item, 7, Some(owner));
        close_inventory_note(&mut h, item, owner);
        h.frame(vec![Event::Text("needle".into())]);
        assert_eq!(h.st.search, "needle", "closing the note preserves the active search field");
    }

    #[test]
    fn trash_button_is_right_of_loaded_count_and_opens_same_confirmation() {
        let mut h = Harness::new();
        h.select(id(8100), false);
        let button = h.trash_button(h.st.ui_id);
        let count = h.text(&aurora_i18n::tr!(
            "ui-inventory-objects-loaded",
            value0 = aurora_i18n::integer(h.world.inventory.total_count() as i64)
        ));
        assert!(button.left() > count.right());
        assert!(button.left() - count.right() < 18.0, "the count sits beside the trash button");
        assert!((button.center().y - count.center().y).abs() < 3.0);
        assert!(h.click(button.center(), Default::default()).is_empty());
        assert!(matches!(&h.st.dialog, Some(EditDialog::Delete(ids, false)) if *ids == vec![id(8100)]));
        h.frame(Vec::new());
        assert!(
            h.click(h.text(aurora_i18n::tr!("common-cancel")).center(), Default::default())
                .is_empty()
        );
        assert!(h.st.dialog.is_none());
        assert_eq!(h.world.inventory.items[&id(8100)].parent, id(8000));
    }

    #[test]
    fn inventory_count_hover_shows_live_items_and_folders_in_both_layouts() {
        fn collect(shape: &Shape, texts: &mut Vec<String>) {
            match shape {
                Shape::Text(text) => texts.push(text.galley.text().to_owned()),
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, texts)),
                _ => {}
            }
        }
        for (classic, width) in [(true, 680.0), (false, 680.0), (false, 1180.0)] {
            let mut h = Harness::new();
            h.classic = classic;
            super::super::super::widgets::size_floater(&h.ctx, "inventory", egui::vec2(width, 800.0));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            assert_eq!(h.world.inventory.item_count(), 14);
            assert_eq!(h.world.inventory.folders.len(), 5);
            for folders in [5, 4] {
                if folders == 4 {
                    h.world.inventory.remove(&[id(8001)]);
                }
                h.frame(Vec::new());
                let total = aurora_i18n::integer(14 + folders);
                let label = if classic {
                    aurora_i18n::tr!("ui-inventory-objects-loaded", value0 = total)
                } else {
                    aurora::item_count(&h.world.inventory, aurora::Layout::of_window(&h.ctx, "inventory"))
                };
                let position = h.text(&label).center();
                h.frame(vec![Event::PointerMoved(position)]);
                for _ in 0..8 {
                    h.frame(Vec::new());
                }
                let details = aurora_i18n::tr!(
                    "inventory-count-tooltip",
                    items = aurora_i18n::integer(14),
                    folders = aurora_i18n::integer(folders)
                );
                let tooltip = if classic { format!("{label}\n{details}") } else { details };
                let mut texts = Vec::new();
                for shape in &h.output.shapes {
                    collect(&shape.shape, &mut texts);
                }
                assert!(
                    texts.contains(&tooltip),
                    "classic={classic}, width={width}, folders={folders}, expected={tooltip:?}, painted={texts:?}"
                );
            }
        }
    }

    #[test]
    fn delete_keeps_text_input_priority_and_blocks_modified_keys_pending_and_protected_selection() {
        let mut h = Harness::new();
        h.select(id(8100), false);
        h.frame(vec![delete_key(egui::Modifiers::CTRL)]);
        assert!(h.st.dialog.is_none());
        for item in [id(1), id(8003)] {
            h.select(item, false);
            h.frame(vec![delete_key(Default::default())]);
            h.click(h.trash_button(h.st.ui_id).center(), Default::default());
            assert!(h.st.dialog.is_none(), "system and library folders are protected");
        }
        h.st.selection.clear();
        h.frame(Vec::new());
        h.click(h.trash_button(h.st.ui_id).center(), Default::default());
        assert!(h.st.dialog.is_none());
        h.select(id(8100), false);
        h.st.pending = Some(Uuid::new_v4());
        h.frame(vec![delete_key(Default::default())]);
        h.click(h.trash_button(h.st.ui_id).center(), Default::default());
        assert!(h.st.dialog.is_none());
        h.st.pending = None;
        h.prefs.protected.insert(id(8000));
        h.select(id(8000), false); // the locked folder itself; its contents stay ordinary
        h.frame(vec![delete_key(Default::default())]);
        h.click(h.trash_button(h.st.ui_id).center(), Default::default());
        assert!(h.st.dialog.is_none());
        h.prefs.protected.clear();
        let mut worn = Facts::from_world(&h.world, false);
        worn.worn.insert(id(8100));
        assert!(!super::super::delete::allowed(&h.world.inventory, &[id(8100)], &h.prefs, &worn));
        assert!(!super::super::delete::allowed(&h.world.inventory, &[id(8000)], &h.prefs, &worn));
        h.select(id(8100), false);
        h.st.begin_rename(&h.world.inventory, id(8100));
        h.frame(Vec::new());
        assert!(h.ctx.text_edit_focused());
        h.frame(vec![delete_key(Default::default())]);
        assert!(h.st.dialog.is_none());
        assert_eq!(
            h.st.rename.as_ref().expect("rename").name,
            "",
            "Delete edits the selected name text"
        );
    }

    #[test]
    fn folder_window_delete_uses_its_own_selection_and_trash_items_request_purge() {
        let mut h = Harness::new();
        let trash = h.add_trash();
        let mut item = h.world.inventory.items[&id(8100)].clone();
        item.parent = trash;
        h.world.inventory.server_updated(Vec::new(), vec![item]);
        h.st.open_folder_window(trash);
        let window = h.st.windows[0].id;
        super::super::super::widgets::place_floater(
            &h.ctx,
            &format!("inventory_{window}"),
            egui::pos2(30.0, 50.0),
            egui::vec2(420.0, 440.0),
        );
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.click(h.row_in(id(8100), &format!("inventory_{window}")), Default::default());
        h.frame(vec![delete_key(Default::default())]);
        assert!(h.st.dialog.is_none());
        assert!(matches!(&h.st.windows[0].state.dialog, Some(EditDialog::Delete(ids, true)) if *ids == vec![id(8100)]));
        h.frame(Vec::new());
        let actions = h.click(h.text(aurora_i18n::tr!("ui-inventory-dialogs-purge")).center(), Default::default());
        assert!(
            matches!(&actions[..], [InvAction::Delete(deletion)] if deletion.change.removed == vec![id(8100)] && matches!(&deletion.change.operations[..], [aurora_net::inventory::operations::Operation::Delete { id: item, folder: false }] if *item == id(8100)))
        );
    }

    fn escape() -> Event {
        Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    impl Harness {
        fn row_alpha(&self, item: Uuid) -> u8 {
            let label = if self.world.inventory.folders.contains_key(&item) {
                folder_name(&self.world.inventory, item)
            } else {
                rules::name(&self.world.inventory, item)
            };
            fn find(shape: &Shape, label: &str) -> Option<u8> {
                match shape {
                    Shape::Text(text) if text.galley.text().starts_with(label) => {
                        let alpha = text.override_text_color.map(|color| color.a()).unwrap_or_else(|| {
                            text.galley
                                .rows
                                .iter()
                                .flat_map(|row| &row.visuals.mesh.vertices)
                                .map(|vertex| {
                                    if vertex.color == egui::Color32::PLACEHOLDER {
                                        text.fallback_color.a()
                                    } else {
                                        vertex.color.a()
                                    }
                                })
                                .max()
                                .unwrap_or_default()
                        });
                        Some((f32::from(alpha) * text.opacity_factor).round() as u8)
                    }
                    Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                    _ => None,
                }
            }
            self.output
                .shapes
                .iter()
                .find_map(|shape| find(&shape.shape, &label))
                .expect("painted row")
        }
    }

    #[test]
    fn cut_feedback_fades_rows_until_cancelled_in_every_inventory_layout() {
        for (classic, width) in [(true, 680.0), (false, 460.0), (false, 740.0), (false, 1100.0)] {
            let mut h = Harness::new();
            h.classic = classic;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(400.0, 40.0), egui::vec2(width, 950.0));
            // Switching from the tree to the explorer must reveal the source
            // folder before sending its row a native shortcut.
            h.st.show_original(&h.world.inventory, id(8109));
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.select(id(8109), false);
            h.frame(vec![Event::Cut]);
            h.frame(Vec::new());
            assert!((127..=128).contains(&h.row_alpha(id(8109))), "{classic}, {width}");
            assert_eq!(h.row_alpha(id(8100)), 255);
            // Changing the destination selection must not cancel the source.
            h.select(id(8001), false);
            assert!((127..=128).contains(&h.row_alpha(id(8109))));
            h.frame(vec![Event::Copy]);
            h.frame(Vec::new());
            assert_eq!(h.row_alpha(id(8109)), 255, "a new inventory copy replaces the cut");
            h.select(id(8109), false);
            h.frame(vec![Event::Cut]);
            h.frame(vec![escape()]);
            assert!(!h.st.cut);
            assert!(h.st.clipboard.is_empty());
            assert_eq!(h.row_alpha(id(8109)), 255);
            h.select(id(8109), false);
            h.frame(vec![Event::Copy]);
            h.frame(Vec::new());
            assert_eq!(h.row_alpha(id(8109)), 255, "copy never fades rows");
            let copied = h.st.clipboard.clone();
            h.frame(vec![escape()]);
            assert_eq!(h.st.clipboard, copied, "Escape preserves an ordinary copy");
        }
    }

    #[test]
    fn cut_folder_feedback_reaches_descendants_and_survives_refused_paste() {
        for classic in [true, false] {
            let mut h = Harness::new();
            h.classic = classic;
            super::super::super::widgets::place_floater(&h.ctx, "inventory", egui::pos2(400.0, 40.0), egui::vec2(460.0, 950.0));
            let mut child = h.world.inventory.items[&id(8104)].clone();
            child.id = id(8200);
            child.parent = id(8001);
            child.name = "Cut folder child".into();
            h.world.inventory.add_items(vec![child]);
            for _ in 0..4 {
                h.frame(Vec::new());
            }
            h.select(id(8001), false);
            h.frame(vec![Event::Cut]);
            h.frame(Vec::new());
            assert!((127..=128).contains(&h.row_alpha(id(8001))));
            assert!((127..=128).contains(&h.row_alpha(id(8200))));
            assert_eq!(h.row_alpha(id(8104)), 255);
            // A folder cannot be pasted into itself: keep the pending cut.
            assert!(h.paste().is_empty());
            h.frame(Vec::new());
            assert!(h.st.cut);
            assert!((127..=128).contains(&h.row_alpha(id(8200))));
            h.st.clipboard_output(&[egui::OutputCommand::CopyText("a different field".into())]);
            h.frame(Vec::new());
            assert_eq!(h.row_alpha(id(8200)), 255);
        }
    }

    #[test]
    fn cut_feedback_tracks_native_clipboard_replacement_and_shared_windows() {
        let mut h = Harness::new();
        h.st.open_folder_window(id(8000));
        let window = h.st.windows[0].id;
        super::super::super::widgets::place_floater(
            &h.ctx,
            &format!("inventory_{window}"),
            egui::pos2(20.0, 50.0),
            egui::vec2(600.0, 800.0),
        );
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.select(id(8109), false);
        h.frame(vec![Event::Cut]);
        h.frame(Vec::new());
        assert!(h.st.windows[0].state.cut);
        let marker = h.st.clipboard[0].to_string();
        h.st.clipboard_changed(Some(&marker));
        assert!(h.st.cut, "returning to the viewer keeps its own marker");
        h.st.clipboard_changed(None);
        h.frame(Vec::new());
        assert!(!h.st.cut);
        assert!(!h.st.windows[0].state.cut);
        assert_eq!(h.row_alpha(id(8109)), 255);
        h.st.windows.clear();
        h.select(id(8109), false);
        h.frame(vec![Event::Cut]);
        assert!(h.frame(vec![Event::Paste("outside text".into())]).is_empty());
        assert!(!h.st.cut);
        h.select(id(8109), false);
        h.frame(vec![Event::Cut]);
        h.select(id(8001), false);
        assert!(matches!(&h.paste()[..], [InvAction::Edit(change)] if change.move_only()));
        assert!(h.st.consume_clipboard);
        // The successful mutation path consumes the cut in all windows.
        h.st.cancel_cut();
        h.frame(Vec::new());
        assert_eq!(h.row_alpha(id(8109)), 255);
    }

    #[test]
    fn native_copy_events_copy_every_selected_item_and_allow_repeated_paste() {
        let mut h = Harness::new();
        h.select(id(8100), false);
        h.select(id(8104), true);
        assert_eq!(h.st.selection.len(), 2);
        assert!(h.frame(vec![Event::Copy]).is_empty());
        assert_eq!(h.st.clipboard, vec![id(8100), id(8104)]);
        assert!(!h.st.cut);
        assert!(
            h.output
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if *text == id(8100).to_string()))
        );
        h.select(id(8001), false);
        for _ in 0..2 {
            let actions = h.paste();
            assert!(
                matches!(&actions[..], [InvAction::Edit(change)] if change.copies.len() == 2 && change.copies.iter().all(|copy| copy.parent == id(8001)))
            );
            assert!(!h.st.consume_clipboard);
        }
        assert_eq!(h.world.inventory.items[&id(8100)].parent, id(8000));
    }

    #[test]
    fn purchase_folder_accepts_clipboard_copy_but_keeps_cut_and_links_blocked() {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, id(1));
        crate::world::inventory::demo::seed_received(&mut inv, id(1));
        let purchase = id(8_300_001);
        let item = id(8_300_002);
        let prefs = InventoryPreferences::default();
        let facts = Facts::default();
        let mut st = InventoryUi {
            clipboard: vec![item],
            ..Default::default()
        };
        let mut actions = Vec::new();

        assert!(paste_allowed(&inv, &st, purchase, &prefs, &facts));
        paste(&inv, purchase, false, &mut st, &prefs, &facts, &mut actions);
        assert!(matches!(actions.as_slice(), [InvAction::Edit(change)] if change.copies[0].parent == purchase));
        assert!(!st.consume_clipboard);
        actions.clear();

        paste(&inv, purchase, true, &mut st, &prefs, &facts, &mut actions);
        assert!(actions.is_empty());
        st.cut = true;
        assert!(!paste_allowed(&inv, &st, purchase, &prefs, &facts));
        paste(&inv, purchase, false, &mut st, &prefs, &facts, &mut actions);
        assert!(actions.is_empty());
        assert_eq!(st.message, aurora_i18n::tr!("received-inbox-copy-only"));
    }

    /// The inventory refused every paste under My Outfits. It now follows
    /// the outfit rules: an outfit links what is pasted, the Current Outfit
    /// wears it and leaves the clipboard as it was.
    #[test]
    fn paste_into_an_outfit_links_and_into_the_current_outfit_wears() {
        use aurora_net::inventory::operations::Operation;
        let mut inv = Inventory::default();
        crate::world::appearance::seed_demo(&mut inv, id(1));
        let (outfit, cof, spare_shirt) = (id(703), id(701), id(722));
        let prefs = InventoryPreferences::default();
        let facts = Facts::default();
        let mut st = InventoryUi {
            clipboard: vec![spare_shirt],
            ..Default::default()
        };
        assert!(paste_allowed(&inv, &st, outfit, &prefs, &facts));
        let mut actions = Vec::new();
        paste(&inv, outfit, false, &mut st, &prefs, &facts, &mut actions);
        assert!(
            matches!(&actions[..], [InvAction::Edit(change)]
                if matches!(&change.operations[..], [Operation::Links { parent, links }] if *parent == outfit && links[0].target == spare_shirt)),
            "an outfit links what is pasted"
        );
        st.cut = true;
        actions.clear();
        assert!(paste_allowed(&inv, &st, cof, &prefs, &facts));
        paste(&inv, cof, false, &mut st, &prefs, &facts, &mut actions);
        assert!(
            matches!(&actions[..], [InvAction::Appearance(crate::world::appearance::Action::WearItems { items, replace: true, point: 0 })]
                if *items == vec![spare_shirt]),
            "the Current Outfit wears what is pasted"
        );
        assert!(!st.consume_clipboard, "wearing keeps what was cut");
        // Worn already: nothing to paste, the menu entry stays off.
        st.clipboard = vec![id(710)];
        assert!(!paste_allowed(&inv, &st, cof, &prefs, &facts));
    }

    #[test]
    fn native_cut_moves_no_copy_and_no_transfer_items_without_removing_them_early() {
        let mut h = Harness::new();
        h.select(id(8109), false);
        h.select(id(8110), true);
        h.frame(vec![Event::Cut]);
        assert!(h.st.cut);
        assert_eq!(h.world.inventory.items[&id(8109)].parent, id(8000));
        h.select(id(8001), false);
        let actions = h.paste();
        assert!(h.st.consume_clipboard);
        let [InvAction::Edit(change)] = &actions[..] else {
            panic!("move mutation")
        };
        assert!(change.copies.is_empty());
        assert_eq!(change.operations.len(), 2);
        for op in &change.operations {
            assert!(
                matches!(op, aurora_net::inventory::operations::Operation::Patch { id: item, folder: false, body } if [id(8109), id(8110)].contains(item) && body["parent_id"].as_uuid() == id(8001))
            );
        }
    }

    #[test]
    fn folder_copy_includes_descendants_once_and_refuses_cycles() {
        let mut h = Harness::new();
        let mut item = h.world.inventory.items[&id(8104)].clone();
        item.id = id(8200);
        item.parent = id(8001);
        item.name = "Nested texture".into();
        h.world.inventory.add_items(vec![item]);
        h.frame(Vec::new());
        h.select(id(8001), false);
        h.select(id(8200), true);
        h.frame(vec![Event::Copy]);
        let actions = h.paste();
        assert!(actions.is_empty(), "cannot copy a folder into itself");
        h.select(id(8100), false); // Paste into this item's parent.
        let actions = h.paste();
        let [InvAction::Edit(change)] = &actions[..] else {
            panic!("folder copy")
        };
        assert_eq!(change.operations.len(), 1);
        assert_eq!(change.copies.len(), 1);
        assert_eq!(change.copies[0].item, id(8200));
        assert_eq!(h.world.inventory.items[&id(8200)].parent, id(8001));
    }

    #[test]
    fn keyboard_obeys_permissions_pending_mutations_and_external_clipboard_changes() {
        let mut h = Harness::new();
        h.select(id(8109), false);
        h.frame(vec![Event::Copy]); // Still available for Paste as link.
        h.select(id(8001), false);
        assert!(h.paste().is_empty(), "no-copy item cannot be duplicated");
        h.select(id(8000), false); // the locked folder itself
        h.prefs.protected.insert(id(8000));
        h.frame(vec![Event::Cut]);
        assert!(!h.st.cut);
        assert_eq!(h.st.clipboard, vec![id(8109)]);
        h.prefs.protected.clear();
        h.select(id(8100), false);
        h.st.pending = Some(id(99));
        h.frame(vec![Event::Cut]);
        assert_eq!(h.st.clipboard, vec![id(8109)]);
        assert!(!h.st.cut);
        h.st.pending = None;
        h.frame(vec![Event::Copy]);
        h.select(id(8001), false);
        assert!(h.frame(vec![Event::Paste("external text".into())]).is_empty());
        assert!(h.frame(vec![Event::Paste(id(8104).to_string())]).is_empty());
        assert_eq!(h.st.clipboard, vec![id(8100)]);
    }

    #[test]
    fn real_shortcuts_can_copy_again_and_cut_a_no_copy_item_while_a_copy_is_arriving() {
        let mut h = Harness::new();
        h.select(id(8100), false);
        h.frame(vec![Event::Copy]);
        h.select(id(8001), false);
        let actions = h.paste();
        let [InvAction::Edit(change)] = &actions[..] else {
            panic!("first copy")
        };
        h.st.begin_mutation(id(99), change);
        h.st.watch_copy(
            id(99),
            &aurora_net::inventory::operations::Reply {
                contents: Vec::new(),
                folders: Vec::new(),
                moves_queued: false,
                refresh: change.refresh.clone(),
                copies: change.copies.clone(),
                removed: Vec::new(),
                created: Default::default(),
            },
        );
        assert!(h.st.busy(), "copy remains visibly in progress");
        assert!(
            matches!(&h.paste()[..], [InvAction::Edit(change)] if change.copies.len() == 1),
            "Ctrl+V remains available"
        );
        h.select(id(8109), false);
        h.frame(vec![Event::Cut]);
        h.select(id(8001), false);
        assert!(
            matches!(&h.paste()[..], [InvAction::Edit(change)] if change.move_only()),
            "Ctrl+X/V can move a no-copy item during another copy"
        );
        assert_eq!(
            h.world.inventory.items[&id(8100)].parent,
            id(8000),
            "copy never consumes the original"
        );
    }

    #[test]
    fn text_fields_keep_copy_cut_and_paste_and_return_control_to_the_list_on_click() {
        let mut h = Harness::new();
        h.select(id(8100), false);
        h.frame(vec![Event::Copy]);
        h.st.begin_rename(&h.world.inventory, id(8100));
        h.frame(Vec::new());
        assert!(h.ctx.text_edit_focused());
        h.frame(vec![Event::Copy]);
        assert_eq!(h.st.clipboard, vec![id(8100)]);
        assert!(
            h.output
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if *text == rules::name(&h.world.inventory, id(8100))))
        );
        h.frame(vec![Event::Cut]);
        assert!(!h.st.cut);
        h.frame(vec![Event::Paste("New name".into())]);
        assert_eq!(h.st.rename.as_ref().expect("rename").name, "New name");
        h.frame(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        h.frame(Vec::new());
        h.select(id(8100), false);
        h.frame(vec![Event::Cut]);
        assert!(h.st.cut);
    }

    #[test]
    fn folder_windows_share_clipboard_and_only_the_focused_list_handles_paste() {
        let mut h = Harness::new();
        h.st.open_folder_window(id(8000));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let window = h.st.windows[0].id;
        h.ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::unique(format!("inventory_{window}")).with("place_pos"),
                egui::pos2(30.0, 50.0),
            )
        });
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.click(h.row_in(id(8100), &format!("inventory_{window}")), Default::default());
        assert_eq!(h.st.windows[0].state.selected, Some(id(8100)));
        h.frame(vec![Event::Copy]);
        assert_eq!(h.st.clipboard, vec![id(8100)]);
        h.st.open_folder_window(id(8001));
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        let dest = &h.st.windows[1].state;
        let root = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique(format!("inventory_{}", dest.ui_id))))
            .expect("destination window");
        h.click(root.center(), Default::default());
        assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st.windows[1].state))));
        let dest_window = h.st.windows[1].id;
        let actions = h.paste();
        // the paste is answered in the window that asked for it (#4700)
        assert!(matches!(&actions[..], [InvAction::Panel { editor, action }]
            if *editor == dest_window
                && matches!(&**action, InvAction::Edit(change) if change.copies.len() == 1 && change.copies[0].parent == id(8001))));
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("unrelated_widget")));
        assert!(h.paste().is_empty());
    }

    /// Real Delete / Enter input, selection paint, scrolling and another Delete
    /// in all four layouts, including the explorer's temporarily swapped tree.
    #[test]
    fn deletion_result_preserves_or_advances_the_visible_selection_in_every_layout() {
        let mut failures = Vec::new();
        for (classic, width) in [(true, 680.0), (false, 440.0), (false, 800.0), (false, 1180.0)] {
            for confirm in [true, false] {
                for filtered in [false, true] {
                    for outcome in ["success", "failure", "queued", "changed selection"] {
                        let case = format!("classic={classic}, width={width}, confirm={confirm}, filtered={filtered}, {outcome}");
                        // Report every layout in a single regression run.
                        let result = std::panic::catch_unwind(|| {
                            let mut h = Harness::new();
                            h.classic = classic;
                            h.ctx.global_style_mut(|style| style.animation_time = 0.0);
                            h.add_trash();
                            h.prefs.confirm_delete = confirm;
                            super::super::super::widgets::place_floater(
                                &h.ctx,
                                "inventory",
                                egui::pos2(10.0, 40.0),
                                egui::vec2(width, 950.0),
                            );
                            h.st.show_original(&h.world.inventory, id(8100));
                            if filtered {
                                // Content names keep this search independent of the UI language.
                                let source = h.world.inventory.items[&id(8100)].clone();
                                h.world.inventory.add_items(
                                    (0..3)
                                        .map(|n| aurora_net::inventory::InvItem {
                                            id: id(21_000 + n),
                                            name: format!("Delete regression {n}"),
                                            ..source.clone()
                                        })
                                        .collect(),
                                );
                                h.st.search = "Delete regression".into();
                                h.st.expand_all = Some(true);
                                h.st.reveal = None;
                                h.st.reveal_path.clear();
                            }
                            for _ in 0..4 {
                                h.frame(Vec::new());
                            }
                            let order = keyboard::shown_order(&h.st);
                            assert_eq!(
                                h.st.shown_order,
                                if filtered {
                                    keyboard::ShownOrder::Results
                                } else if h.st.aurora.is_some_and(|frame| frame.layout != aurora::Layout::Compact) {
                                    keyboard::ShownOrder::Flat
                                } else {
                                    keyboard::ShownOrder::Plain
                                }
                            );
                            let index = order
                                .iter()
                                .position(|row| h.world.inventory.items.contains_key(row))
                                .unwrap_or_else(|| panic!("no item row: {case}; order={order:?}"));
                            let (target, expected, other) = (order[index], order[index + 1], order[index + 2]);
                            h.select(target, false);
                            h.frame(Vec::new());
                            let selected_face = h.row_face(target).expect("selected row has a painted highlight");
                            assert_ne!(h.row_face(expected), Some(selected_face), "the successor starts unselected");
                            let mut actions = h.frame(vec![delete_key(Default::default())]);
                            if confirm {
                                assert!(actions.is_empty() && h.st.dialog.is_some());
                                h.frame(Vec::new());
                                actions = h.frame(vec![key(egui::Key::Enter)]);
                                actions.extend(h.frame(Vec::new()));
                            } else {
                                assert!(h.st.dialog.is_none(), "disabled confirmation submits directly");
                            }
                            let [InvAction::Delete(deletion)] = &actions[..] else {
                                panic!("confirmed deletion must submit one mutation ({classic}, {width})")
                            };
                            assert_eq!(h.st.selection, HashSet::from([target]), "submission must not speculate");
                            let request = id(90_000);
                            h.st.begin_mutation(request, &deletion.change);
                            h.st.begin_delete(request, deletion.selection.clone());
                            if outcome == "changed selection" {
                                // Let the progress footer settle before locating
                                // the row the human can now click.
                                h.frame(Vec::new());
                                h.frame(Vec::new());
                                h.select(other, false);
                                assert_eq!(h.st.selected, Some(other), "the new click must reach its intended row");
                            }
                            let success = outcome != "failure";
                            h.st.finish_delete(request, success, outcome == "queued");
                            h.st.finish_mutation(success);
                            if outcome == "queued" {
                                h.frame(Vec::new());
                                assert_eq!(h.st.selected, Some(target), "queued is not an observed move");
                            }
                            if success {
                                rules::demo_mutate(&mut h.world.inventory, h.world.agent_id, deletion.change.clone()).expect("delete");
                            }
                            for _ in 0..3 {
                                h.frame(Vec::new());
                            }
                            let expected = match outcome {
                                "failure" => target,
                                "changed selection" => other,
                                _ => expected,
                            };
                            assert_eq!(h.st.selection, HashSet::from([expected]), "{case}");
                            assert_eq!((h.st.selected, h.st.anchor), (Some(expected), Some(expected)), "{case}");
                            h.row(expected); // text, row and clipping must all be inside this list's viewport
                            assert_eq!(
                                h.row_face(expected),
                                Some(selected_face),
                                "the surviving row is visibly highlighted: {case}"
                            );
                            assert!(h.ctx.memory(|m| m.has_focus(focus_id(&h.st))), "list focus: {case}");
                            let mut release = delete_key(Default::default());
                            if let Event::Key { pressed, .. } = &mut release {
                                *pressed = false;
                            }
                            h.frame(vec![release]);
                            let actions = h.frame(vec![delete_key(Default::default())]);
                            if confirm {
                                assert!(
                                    actions.is_empty()
                                        && matches!(&h.st.dialog, Some(EditDialog::Delete(ids, false)) if *ids == vec![expected]),
                                    "second Delete: {case}"
                                );
                            } else {
                                assert!(matches!(&actions[..], [InvAction::Delete(_)]), "second Delete: {case}");
                            }
                        });
                        if result.is_err() {
                            failures.push(case);
                        }
                    }
                }
            }
        }
        assert!(failures.is_empty(), "failed inventory layouts: {failures:#?}");
    }
}
