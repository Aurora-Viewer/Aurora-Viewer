// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llagent.cpp, newview/llagent.h,
//   newview/llappearancemgr.cpp,
//   newview/llappearancemgr.h, newview/llfloaterperms.cpp,
//   newview/llfloaterperms.h, newview/llinventorybridge.cpp,
//   newview/llinventorybridge.h, newview/llinventoryfunctions.cpp,
//   newview/llpreviewanim.cpp, newview/llpreviewanim.h,
//   newview/llpreviewnotecard.cpp, newview/llpreviewnotecard.h,
//   newview/llviewerinventory.cpp, newview/llviewerinventory.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/rlvlocks.cpp, newview/rlvlocks.h, newview/rlvui.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Inventory actions: execute network mutations only after the UI returns.

use super::*;
use crate::ui::inventory::{InvAction, plays};
use crate::world::inventory::actions as rules;
use std::collections::{HashSet, VecDeque};
use uuid::Uuid;

/// What the undo history does with a change (`world::inventory::undo`).
enum Undo {
    /// Not the user's own (outfits, listings, scripts…): not recorded.
    Skip,
    /// The user's change: a step once the server accepts it.
    Record,
    /// An undo (true) or a redo of this step.
    Step(bool, crate::world::inventory::undo::Step),
}

impl App {
    pub(super) fn log_inventory_give_drop(&self, items: &[Uuid]) {
        if !log::log_enabled!(log::Level::Debug) {
            return;
        }
        let inventory = &self.world.inventory;
        let worn = crate::ui::appearance::items::worn_items(&self.world);
        for &id in items {
            let result = rules::offer(inventory, id, &worn);
            let item = inventory.items.get(&id);
            log::debug!(
                "inventory chat give preflight: asset_type={:?}, current_transfer={:?}, next_owner_transfer={:?}, worn={}, result={:?}",
                item.map(|item| item.asset_type),
                item.map(|item| rules::held(inventory, item) & rules::TRANSFER != 0),
                item.map(|item| item.next_owner_mask & rules::TRANSFER != 0),
                worn.contains(&id),
                result.map(|_| ())
            );
        }
    }

    fn offer_feedback(&mut self, reason: crate::world::inventory::outgoing::Feedback) {
        let text = reason.text();
        self.inventory_ui.message.clone_from(&text);
        self.world.system_notice(text, crate::world::notice_topics::Topic::Items);
    }

    pub(super) fn poll_inventory_offers(&mut self) {
        use crate::world::inventory::outgoing::Effect;
        let session = self.world.login.as_ref().map(|login| login.session_id);
        for effect in self.world.inventory.poll_offers(session) {
            match effect {
                Effect::Sent {
                    recipient,
                    name,
                    folder,
                    context,
                } => {
                    let in_session = self.inventory_ui.offers_in_session.contains(&recipient);
                    self.world.inventory_offer_sent(recipient, &name, folder, in_session, context);
                    self.fire_beam(recipient, glam::DVec3::ZERO);
                }
                Effect::Feedback(reason) => self.offer_feedback(reason),
                Effect::Check(cmd) => self.send(*cmd),
            }
        }
    }

    pub(super) fn demo_inventory_offer(&mut self, cmd: &NetCommand) -> bool {
        use aurora_net::{InventoryOfferStatus, inventory::ais::ItemReads};
        match cmd {
            NetCommand::OfferInventory { receipt, .. } => {
                let mode = std::env::var("AURORA_DEMO_INVENTORY").unwrap_or_default();
                if mode != "offer-unsent" {
                    let _ = receipt.try_send(InventoryOfferStatus::Transmitted);
                    if mode != "offer-uncertain" {
                        let _ = receipt.try_send(InventoryOfferStatus::Acknowledged);
                    }
                }
            }
            NetCommand::CheckInventoryOffer { items, reply, .. } => {
                // The synthetic simulator processed the offer but lost its ACK.
                let mut reads = ItemReads::default();
                for id in items {
                    if std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|v| v == "offer-uncertain") && *id == Uuid::from_u128(8109) {
                        reads.missing.push(*id);
                    } else if let Some(it) = self.world.inventory.items.get(id) {
                        reads.items.push(it.clone());
                    } else {
                        reads.missing.push(*id);
                    }
                }
                let _ = reply.try_send(reads);
            }
            _ => return false,
        }
        true
    }

    /// `AURORA_DEMO_INVENTORY=big,toggle=…,churn=…`: open and close the
    /// window, and change one item now and then, once in the world.
    pub(super) fn demo_big_inventory(&mut self, big: &crate::world::inventory::demo::Big) {
        use std::sync::OnceLock;
        use std::sync::atomic::{AtomicU64, Ordering};
        static START: OnceLock<Instant> = OnceLock::new();
        static CHURNS: AtomicU64 = AtomicU64::new(0);
        if !matches!(self.screen, Screen::World) {
            return;
        }
        let first = START.get().is_none();
        let elapsed = START.get_or_init(Instant::now).elapsed();
        if first && big.appearance {
            self.panels.appearance = true;
            self.panels.inventory = false;
        }
        if big.toggle > 0.0 {
            let open = ((elapsed.as_secs_f32() / big.toggle) as u64).is_multiple_of(2);
            if open != self.panels.inventory {
                log::info!("demo inventory window open={open}");
                self.panels.inventory = open;
            }
        }
        if let Some(due) = (elapsed.as_millis() as u64).checked_div(big.churn_ms)
            && CHURNS.swap(due, Ordering::Relaxed) != due
        {
            let id = Uuid::from_u128(21_000_000 + u128::from(due % 2_000));
            if let Some(mut item) = self.world.inventory.items.get(&id).cloned() {
                item.desc = format!("Update {due}");
                self.world.inventory.server_updated(Vec::new(), vec![item]);
            }
        }
        // `menu`: the item menu on nine objects of the loose folder, once
        // the window has shown them a moment, held open as long as the
        // window is (a pointer that leaves it does not close it)
        static MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if big.menu && self.panels.inventory && elapsed.as_secs() >= 4 {
            let ids: Vec<Uuid> = (0..9_u128)
                .map(|n| Uuid::from_u128(21_000_000 + n))
                .filter(|id| self.world.inventory.items.contains_key(id))
                .collect();
            if let Some(first) = ids.first().copied() {
                if !MENU.swap(true, Ordering::Relaxed) {
                    log::info!("demo inventory menu on {} items", ids.len());
                }
                self.inventory_ui.demo_menu_on(first, ids);
            }
        }
        // `wear`: an outfit link made then taken away, as the replies of a
        // wear and a detach apply them (`remove` of what the reply removed,
        // nothing for a new link, then the new records)
        static WEARS: AtomicU64 = AtomicU64::new(0);
        if let Some(due) = (elapsed.as_millis() as u64).checked_div(big.wear_ms)
            && WEARS.swap(due, Ordering::Relaxed) != due
            && let Some(folder) = crate::world::appearance::cof(&self.world.inventory).or(Some(self.world.inventory.root))
            && let Some(target) = self.world.inventory.items.get(&crate::world::inventory::demo::BIG_LINKED).cloned()
        {
            let link_id = Uuid::from_u128(29_000_000);
            let started = Instant::now();
            let what = if self.world.inventory.items.contains_key(&link_id) {
                self.world.inventory.remove(&[link_id]);
                "taken off"
            } else {
                let link = aurora_net::inventory::InvItem {
                    id: link_id,
                    parent: folder,
                    asset_id: target.id,
                    asset_type: 24,
                    inv_type: target.inv_type,
                    name: target.name.clone(),
                    ..target
                };
                self.world.inventory.remove(&[]);
                self.world.inventory.server_updated(Vec::new(), vec![link]);
                "worn"
            };
            log::info!(
                "demo inventory {what}: {:.1} ms for {} items in {} folders",
                started.elapsed().as_secs_f64() * 1000.0,
                self.world.inventory.items.len(),
                self.world.inventory.folders.len()
            );
        }
    }

    fn take_task_inventory(&mut self, mut request: crate::build::task_inventory::TransferRequest) {
        use crate::build::task_inventory::{self, TransferKind};
        // Both object inventory windows receive the same TaskInventory events.
        // Refresh the item before accepting a confirmation: permissions or the
        // contents can have changed while the dialog was open.
        if let Some(inv) = self.build.contents.objects.get(&request.object) {
            let Some(item) = inv.items.iter().find(|item| item.item_id == request.item.item_id) else {
                self.inventory_ui.message = aurora_i18n::tr!("task-transfer-unavailable").into();
                return;
            };
            request.item = item.clone();
        }
        if !task_inventory::destination(&self.world.inventory, request.folder, &request.item) {
            self.inventory_ui.message = aurora_i18n::tr!("task-transfer-destination").into();
            return;
        }
        let kind = match self.build.task_transfer_kind(&self.world, request.object, &request.item) {
            Ok(kind) => kind,
            Err(error) => {
                self.inventory_ui.message = error.into();
                self.build.status = error.into();
                return;
            }
        };
        if let TransferKind::Move { scripted } = kind {
            let prefs = &mut self.settings.inventory;
            let warn = if scripted {
                &mut prefs.warn_scripted_task_move
            } else {
                &mut prefs.warn_task_move
            };
            if *warn && !task_inventory::approved(request.approved, scripted) {
                // the items of one drop share the dialog of their object and folder
                let mut request = Some(request);
                for pending in &mut self.task_transfer {
                    request = request.and_then(|r| pending.join(r));
                }
                if let Some(request) = request {
                    self.task_transfer
                        .push_back(ui::inventory::task_drop::PendingTransfer::new(request, scripted));
                }
                return;
            }
            if *warn && request.ignore_warning && request.approved == Some(scripted) {
                *warn = false;
                self.settings.save();
                // the dialogs still waiting for this warning need no answer now
                let (released, waiting): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.task_transfer)
                    .into_iter()
                    .partition(|pending| pending.scripted == scripted);
                self.task_transfer = waiting;
                for waiting in released.into_iter().flat_map(|pending| pending.requests) {
                    self.take_task_inventory(waiting);
                }
            }
        }
        let Some(o) = self
            .world
            .objects
            .index_of_uuid(&request.object)
            .and_then(|i| self.world.objects.get(i))
        else {
            return;
        };
        self.build.send(aurora_net::build::BuildCmd::MoveTaskInventory {
            handle: o.key.region,
            local_id: o.key.local_id,
            item_id: request.item.item_id,
            folder_id: request.folder,
        });
        if matches!(kind, TransferKind::Move { .. }) {
            if let Some(inv) = self.build.contents.objects.get_mut(&request.object) {
                inv.items.retain(|i| i.item_id != request.item.item_id);
            }
            if let Some(c) = self.interactions.contents.as_mut().filter(|c| c.target.object == request.object)
                && let Some(Ok(items)) = c.result.as_mut()
            {
                items.retain(|i| i.id != request.item.item_id);
            }
            self.build.contents_changed(request.object);
        }
        self.flush_build();
        self.world.inventory.request(request.folder);
        self.inventory_ui.message = aurora_i18n::tr!("task-transfer-requested").into();
    }

    /// The inventory pane an action came from: the right pane of the
    /// dual-panel layout, an open folder or additional window by its id, or
    /// the main window for everything else.
    pub(super) fn inventory_pane(&mut self, editor: Uuid) -> &mut crate::ui::inventory::InventoryUi {
        pane_of(&mut self.inventory_ui, &mut self.dual_inventory_ui, editor)
    }

    pub(super) fn document_state(&mut self, editor: Uuid) -> Option<&mut crate::ui::inventory::InventoryUi> {
        if editor == ui::inventory::DUAL_PANE {
            return Some(&mut self.dual_inventory_ui);
        }
        if self.inventory_ui.ui_id == editor {
            return Some(&mut self.inventory_ui);
        }
        if let Some(index) = self.inventory_ui.windows.iter().position(|w| w.state.ui_id == editor) {
            return Some(self.inventory_ui.windows[index].state.as_mut());
        }
        self.task_document_state(editor)
    }

    pub(super) fn notecard_copy_submitted(&mut self, editor: Uuid, notecard: Uuid, result: Result<(), String>) {
        if let Some(st) = self.document_state(editor).filter(|st| st.preview == Some(notecard)) {
            st.preview_message = result.err().unwrap_or_else(|| aurora_i18n::tr!("notecard-copy-requested").into());
        }
    }

    pub(super) fn notecard_inventory_copied(
        &mut self,
        editor: Uuid,
        notecard: Uuid,
        open: bool,
        result: Result<aurora_net::inventory::InvItem, String>,
    ) {
        match result {
            Ok(item) => {
                self.world.inventory.add_items(vec![item.clone()]);
                if let Some(st) = self.document_state(editor).filter(|st| st.preview == Some(notecard)) {
                    st.preview_message = aurora_i18n::tr!("notecard-copy-complete").into();
                    if open && item.asset_type == 3 {
                        self.show_place_profile(crate::world::place_details::Source::Landmark {
                            item: item.id,
                            asset: item.asset_id,
                        });
                    }
                }
            }
            Err(reason) => self.notecard_copy_submitted(editor, notecard, Err(reason)),
        }
    }

    pub(super) fn open_notecard_attachment(&mut self, editor: Uuid, notecard: Uuid, marker: char, copy: bool, object: Uuid) {
        let texture_preview = self.world.inventory.can_preview(0);
        let Some(st) = self.document_state(editor).filter(|st| st.preview == Some(notecard)) else {
            return;
        };
        if st.save_pending
            || !st
                .preview_text
                .as_ref()
                .is_some_and(|r| r.as_ref().is_ok_and(|text| text.contains(marker)))
        {
            return;
        }
        let Some(attachment) = st.preview_source.as_ref().and_then(|source| source.attachment(marker)) else {
            return;
        };
        if !attachment.saved {
            st.preview_message = aurora_i18n::tr!("notecard-attachment-unsaved").into();
            st.dialog = Some(crate::ui::inventory::EditDialog::SaveEmbedded(notecard));
            return;
        }
        let item = attachment.item.clone();
        if copy || item.asset_type == 3 {
            if !copy
                && let Some(original) = self
                    .world
                    .inventory
                    .items
                    .values()
                    .find(|it| it.asset_type == 3 && it.asset_id == item.asset_id)
            {
                self.show_place_profile(crate::world::place_details::Source::Landmark {
                    item: original.id,
                    asset: original.asset_id,
                });
                return;
            }
            let handle = self
                .world
                .objects
                .index_of_uuid(&object)
                .and_then(|idx| self.world.objects.get(idx))
                .map(|o| o.key.region);
            self.send(NetCommand::CopyNotecardInventory {
                editor,
                open: !copy,
                handle,
                object,
                notecard,
                item: Box::new(item),
            });
            return;
        }
        match item.asset_type {
            // RLVa @viewtexture blocks the "preview_texture" floater from any
            // source, a notecard's embedded texture included (rlvui.cpp,
            // RlvUIEnabler::filterFloaterViewXXX)
            0 => {
                if texture_preview {
                    st.attachment_preview = Some(item);
                } else {
                    self.rlva_view_blocked(0);
                }
            }
            2 => {
                let avatar = item.desc.parse::<Uuid>().ok().filter(|id| !id.is_nil()).unwrap_or(item.creator);
                if !avatar.is_nil() {
                    self.profile_ui
                        .open_in(&mut self.world, crate::world::names::NameScope::Roster, avatar);
                }
            }
            1 => {
                st.dialog = Some(crate::ui::inventory::EditDialog::CopyEmbedded(notecard, marker));
                self.scene.sounds.want(item.asset_id);
                self.scene.sounds.play_ui(self.audio_engine.as_ref(), item.asset_id);
            }
            _ => st.dialog = Some(crate::ui::inventory::EditDialog::CopyEmbedded(notecard, marker)),
        }
    }

    pub(super) fn submit_inventory_change(&mut self, change: aurora_net::inventory::operations::Mutation) {
        self.submit_inventory_edit(change, None, Uuid::nil(), Undo::Skip, None);
    }

    pub(super) fn submit_marketplace_paste(&mut self, change: aurora_net::inventory::operations::Mutation, cut: bool, editor: Uuid) {
        self.inventory_ui.consume_clipboard = cut;
        self.submit_inventory_edit(change, None, editor, Undo::Skip, None);
    }

    pub(super) fn submit_inventory_delete(&mut self, deletion: ui::inventory::DeleteRequest) {
        self.inventory_ui.consume_clipboard = false;
        let editor = deletion.selection.window();
        self.submit_inventory_edit(deletion.change, Some(deletion.selection), editor, Undo::Record, None);
    }

    /// Ctrl+Z / Ctrl+Y and the menus' Undo and Redo (`undo` false for a
    /// redo): the history's next step, through the inventory's rules, or
    /// why not in the pane that asked.
    fn inventory_history(&mut self, undo: bool, named: bool, editor: Uuid) {
        // a change on its way (a paste's copies still arriving): said, not
        // silently ignored
        if self.inventory_ui.pending.is_some() || self.world.inventory.undo.busy() {
            self.inventory_pane(editor).message = aurora_i18n::tr!("ui-inventory-wait-for-the-current-change-to-finish").into();
            return;
        }
        let worn: HashSet<Uuid> = crate::ui::appearance::items::worn_labels(&self.world).into_keys().collect();
        let rules_of = crate::world::inventory::undo::Rules {
            protected: &self.settings.inventory.protected,
            worn: &worn,
        };
        match self.world.inventory.plan_history(undo, &rules_of, named) {
            Ok((change, step)) => self.submit_inventory_edit(change, None, editor, Undo::Step(undo, step), None),
            Err(reason) => self.inventory_pane(editor).message = reason,
        }
    }

    /// One inventory change at a time for the whole viewer (the main
    /// window's `pending` is the lock); the pane in `editor` gets the
    /// change's messages and the selection of what it creates.
    fn submit_inventory_edit(
        &mut self,
        mut change: aurora_net::inventory::operations::Mutation,
        selection: Option<ui::inventory::DeleteSelection>,
        editor: Uuid,
        undo: Undo,
        places_folder: Option<Uuid>,
    ) {
        // a "+" New Folder's marks go with this change only, sent or not
        let (in_all, rename) = if places_folder.is_none() {
            (
                std::mem::take(&mut self.inventory_pane(editor).new_folder_in_all),
                take_new_folder(&mut self.inventory_ui, &mut self.dual_inventory_ui, editor, &change),
            )
        } else {
            (None, false)
        };
        if self.inventory_ui.pending.is_some() {
            self.inventory_ui.consume_clipboard = false;
            return;
        }
        if crate::world::appearance::cof(&self.world.inventory).is_some_and(|id| change.refresh.contains(&id))
            && self.appearance_ui.pending.is_some()
        {
            self.inventory_pane(editor).message =
                aurora_i18n::tr!("app-inventory-wait-for-the-outfit-update-before-replacing-its-links").into();
            return;
        }
        let request = Uuid::new_v4();
        change.defer_folder_contents = true;
        self.inventory_mutation_editor = Some(editor);
        log::info!(
            "inventory mutation: {} operations, {} item copies",
            change.operations.len(),
            change.copies.len()
        );
        self.inventory_ui.begin_mutation(request, &change);
        if let Some(requested) = places_folder {
            self.places_ui.expect_legacy_folder(request, requested);
        }
        let inv = &mut self.world.inventory;
        let moves = crate::world::inventory::trash_origins::TrashOrigins::moves(inv, &change);
        inv.trash_origins.begin(request, moves);
        match undo {
            Undo::Skip => {}
            Undo::Record => inv.record_change(request, &change),
            Undo::Step(undo, step) => inv.undo.begin(request, undo, step),
        }
        let delete = selection.is_some();
        if let Some(selection) = selection {
            self.inventory_pane(selection.window()).begin_delete(request, selection);
        }
        self.inventory_ui.pending_refresh.clone_from(&change.refresh);
        // An Auto-sort batch is recognised by its moves and takes this request's
        // id: its result is matched to it, and its new folders are neither
        // shown nor renamed like a "New folder".
        // (the dual panel's own Auto-sort window too)
        let sorter_batch =
            self.inventory_ui.claim_sorter_request(request, &change) || self.dual_inventory_ui.claim_sorter_request(request, &change);
        if places_folder.is_none() {
            let pane = self.inventory_pane(editor);
            pane.expect_created(&change, in_all, rename);
            if sorter_batch {
                // an Auto-sort batch's folders are neither selected nor renamed
                pane.created_selection = None;
                pane.created_in_all = false;
                pane.created_rename = false;
            }
            pane.message.clear();
        }
        // RLVa judges a Delete's moves to the Trash as removals
        if delete {
            self.world.rlva.deletes.insert(request);
        }
        self.send(NetCommand::EditInventory { request, change });
        self.world.rlva.deletes.remove(&request);
    }

    /// An inventory change, after the listings' questions; `drag` when it
    /// comes from a drop on a folder.
    pub(super) fn edit_inventory(&mut self, change: aurora_net::inventory::operations::Mutation, drag: bool, editor: Uuid) {
        self.edit_inventory_with_places_selection(change, drag, editor, None);
    }

    pub(super) fn edit_places_folder(&mut self, change: aurora_net::inventory::operations::Mutation) {
        use aurora_net::inventory::operations::Operation;

        if !self.inventory_ui.external_edit_ready() {
            let reason = aurora_i18n::tr!("ui-inventory-wait-for-the-current-change-to-finish");
            self.places_ui.legacy_folder_notice(reason.to_owned());
            self.world.system_message(reason);
            return;
        }
        if let [Operation::Folder { id, .. }] = change.operations.as_slice() {
            let requested = *id;
            self.edit_inventory_with_places_selection(change, false, Uuid::nil(), Some(requested));
        }
    }

    fn edit_inventory_with_places_selection(
        &mut self,
        change: aurora_net::inventory::operations::Mutation,
        drag: bool,
        editor: Uuid,
        places_folder: Option<Uuid>,
    ) {
        // the clipboard is shared by both panes: the main window holds it
        let cut = std::mem::take(&mut self.inventory_ui.consume_clipboard);
        if let Some(change) = self
            .listings_ui
            .guard_inventory_change(&self.world.inventory, change, cut, drag, editor)
        {
            self.inventory_ui.consume_clipboard = cut;
            self.submit_inventory_edit(change, None, editor, Undo::Record, places_folder);
        }
    }

    /// An animation preview's Play buttons (LLPreviewAnim::play): `asset`
    /// plays for everyone or locally, or stops, whatever the other previews
    /// play. An object's contents use it without opening the inventory's own
    /// animation window.
    pub(super) fn play_preview_animation(&mut self, asset: Uuid, local: bool, start: bool) {
        // (one that plays already starts over)
        if let Some(play) = plays::take(&mut self.inventory_ui.plays, asset).filter(|play| !start || !play.over) {
            if play.local || self.demo {
                self.world.preview_animation(asset, false);
            }
            if !play.local {
                self.send(NetCommand::AgentAnimation { anim: asset, start: false });
            }
        }
        if start {
            self.record_library_asset(asset, 20);
            if local || self.demo {
                self.world.preview_animation(asset, true);
            }
            if !local {
                self.send(NetCommand::AgentAnimation { anim: asset, start: true });
            }
            self.inventory_ui.plays.push(plays::PreviewPlay::new(asset, local));
        }
    }

    /// A motion of ours played to its end: its preview's Play buttons come
    /// back (LLPreviewAnim::draw, cleanup).
    pub(super) fn preview_animation_finished(&mut self, asset: Uuid) {
        plays::take(&mut self.inventory_ui.plays, asset);
        self.world.preview_finished(asset);
    }

    /// LLPreviewAnim::draw: the Play buttons of a preview come back once its
    /// animation, seen playing, no longer does (a script or the simulator
    /// stopped it).
    pub(super) fn poll_preview_animations(&mut self) {
        if self.inventory_ui.plays.is_empty() {
            return;
        }
        let motions = self.world.animations.get(&self.world.agent_id).map_or(&[][..], Vec::as_slice);
        plays::follow(&mut self.inventory_ui.plays, |asset| motions.iter().any(|m| m.id == asset));
    }

    /// "Stop animations" ends the local previews too. Deliberate difference:
    /// LLAgent::stopCurrentAnimations only stops what the simulator signals
    /// (mPlayingAnimations), and leaves a local preview playing.
    pub(super) fn stop_preview_animations(&mut self) {
        for play in std::mem::take(&mut self.inventory_ui.plays) {
            self.world.preview_animation(play.asset, false);
        }
    }

    /// The Inventory window's dual-panel button: the toolbar's
    /// `inventory_dual` does the same (`ui::bars::run_command`).
    fn toggle_dual_inventory(&mut self) {
        self.panels.inventory_dual = !self.panels.inventory_dual;
        ui::inventory::resize_for_dual(&self.egui_ctx, self.panels.inventory_dual);
    }

    /// Demo: the Detach and Delete confirmation's button, then where `item`
    /// is at `log_frame` (worn or active, in the Trash, the wait, the message).
    pub(super) fn demo_detach_delete_steps(&mut self, label: &str, item: uuid::Uuid, confirm: bool, log: bool) {
        let facts = ui::inventory::Facts::from_world(&self.world, self.appearance_ui.pending.is_some());
        if confirm {
            let actions = self
                .inventory_ui
                .demo_confirm_detach_delete(&self.world.inventory, &self.settings.inventory, &facts);
            log::info!("demo {label}: confirmed at frame {}, {} action(s)", self.frame_count, actions.len());
            for action in actions {
                self.apply_inventory_action(action);
            }
        }
        if log {
            log::info!(
                "demo {label}: frame {} worn={} active={} trash={} waiting={} message={:?}",
                self.frame_count,
                facts.worn.contains(&item),
                facts.active_gestures.contains(&item),
                crate::world::inventory::actions::in_type(&self.world.inventory, item, 14),
                self.inventory_ui.demo_detach_waiting(),
                self.inventory_ui.message,
            );
        }
    }

    /// The inventory's windows: the main one (`open`), the right pane, the
    /// additional ones, their documents, dialogs and questions, and what they
    /// ask. Called by the frame that draws the windows and by the photo
    /// mode's (app/photo_inventory.rs). `landmark`: a landmark to teleport to.
    pub(super) fn inventory_windows(
        &mut self,
        ctx: &egui::Context,
        p: &crate::theme::Palette,
        open: &mut bool,
        landmark: &mut Option<Uuid>,
    ) {
        if !self.panels.inventory_dual {
            self.inventory_ui.windows.append(&mut self.dual_inventory_ui.windows);
        }
        if !self.inventory_ui.merchant_requested {
            self.inventory_ui.merchant_requested = true;
            self.send(NetCommand::RequestInventoryMerchant);
        }
        timed!(
            "prepare_inventory_marketplace_commands",
            self.prepare_inventory_marketplace_commands()
        );
        let inventory_actions = timed!(
            "inventory::show",
            ui::inventory::show(
                ctx,
                p,
                &self.skin.icons,
                &mut self.world,
                &mut self.inventory_ui,
                self.panels.inventory_dual.then_some(&mut self.dual_inventory_ui),
                &mut self.settings.inventory,
                open,
                self.appearance_ui.pending.is_some(),
                &self.ui_images,
                &self.inventory_hover_images.ready,
                &self.avatar_pics,
                &self.settings.script_editor,
                // the inventory scenarios were written for the Legacy window,
                // but for Aurora's own
                if self.demo && ui::inventory::aurora_demo_active() {
                    false
                } else {
                    self.settings.classic_inventory || (self.demo && ui::inventory::legacy_demo())
                },
            )
        );
        let marketplace_asked = self.listings_ui.asking();
        for ia in inventory_actions {
            self.photo_inventory_says(&ia);
            match ia {
                ui::inventory::InvAction::TeleportLandmark(asset) => *landmark = Some(asset),
                ui::inventory::InvAction::Panel { editor, action } => match *action {
                    ui::inventory::InvAction::TeleportLandmark(asset) => *landmark = Some(asset),
                    other => self.apply_inventory_action_from(editor, other),
                },
                other => timed!("apply_inventory_action", self.apply_inventory_action(other)),
            }
        }
        self.photo_marketplace_asks(marketplace_asked);
        ui::inventory::default_permissions::show(
            ctx,
            p,
            &mut self.inventory_ui.default_permissions_open,
            &mut self.settings.inventory.creation_permissions,
            &mut self.settings.imports,
        );
        ui::inventory::view::set_picker_sort(ctx, self.settings.inventory.sort);
    }

    /// After the inventory's windows and those that share its settings: the
    /// ones changed since `inventory` and `imports` are applied and saved,
    /// once the button is let go.
    pub(super) fn inventory_settings_follow(
        &mut self,
        ctx: &egui::Context,
        inventory: &ui::inventory::InventoryPreferences,
        imports: &crate::imports::Preferences,
    ) {
        // the dual-panel layout, from the toolbar or the window's button
        self.settings.inventory.dual_panel = self.panels.inventory_dual;
        // LLFloaterPermsDefault::ok: changed defaults are posted again
        let objects = self.settings.inventory.creation_permissions;
        if objects.objects != inventory.creation_permissions.objects && self.in_world() {
            if self.build.default_object_perms.is_some() {
                self.build.default_object_perms = Some(objects.objects);
            }
            self.send(NetCommand::SetDefaultObjectPerms {
                masks: objects.object_masks(),
                initial: false,
            });
        }
        self.inventory_ui.preferences_dirty |= self.settings.inventory != *inventory;
        self.inventory_ui.preferences_dirty |= self.settings.imports != *imports;
        if self.inventory_ui.preferences_dirty && !ctx.input(|input| input.pointer.any_down()) {
            self.inventory_ui.preferences_dirty = false;
            timed!("settings.save", self.settings.save());
        }
    }

    pub(super) fn apply_inventory_action(&mut self, action: InvAction) {
        self.apply_inventory_action_from(Uuid::nil(), action);
    }

    /// `editor`: the pane the action came from (`ui::inventory::DUAL_PANE`
    /// for the right pane of the dual-panel layout, a folder or additional
    /// window's id for that window, nil for the main one).
    pub(super) fn apply_inventory_action_from(&mut self, editor: Uuid, action: InvAction) {
        match action {
            InvAction::Panel { editor, action } => self.apply_inventory_action_from(editor, *action),
            InvAction::DualPanel => self.toggle_dual_inventory(),
            InvAction::DefaultPermissions => self.inventory_ui.default_permissions_open = true,
            InvAction::ExportMenuNotecard { name, text } => {
                let inv = &self.world.inventory;
                let pane = pane_of(&mut self.inventory_ui, &mut self.dual_inventory_ui, editor);
                if let Some(command) = ui::inventory::context_notecards::export(pane, inv, name, text) {
                    self.send(command);
                }
            }
            InvAction::LoadMenuNotecard(item) => {
                let inv = &self.world.inventory;
                let pane = pane_of(&mut self.inventory_ui, &mut self.dual_inventory_ui, editor);
                if let Some(command) = ui::inventory::context_notecards::load(pane, inv, item) {
                    self.send(command);
                }
            }
            InvAction::TakeTask(request) => self.take_task_inventory(*request),
            InvAction::StopConfirmingDelete => self.settings.inventory.confirm_delete = false,
            InvAction::Notice(text) => self.world.system_message(text),
            InvAction::FetchSubtrees(folders) => self.world.fetch_inventory_subtrees(&folders),
            InvAction::Edit(change) => self.edit_inventory(change, false, editor),
            InvAction::Delete(deletion) => {
                if let Some(deletion) = self.listings_ui.guard_inventory_delete(&self.world.inventory, *deletion) {
                    self.submit_inventory_delete(deletion);
                }
            }
            InvAction::Drop(change) => self.edit_inventory(change, true, editor),
            InvAction::History { undo, named } => self.inventory_history(undo, named, editor),
            InvAction::Create { parent, kind, name } => {
                // nil: New from the empty space of Recent, Worn or
                // Favorites, into the type's own folder
                let parent = if parent.is_nil() {
                    let inv = &self.world.inventory;
                    rules::system(inv, kind.types().0.into()).unwrap_or(inv.root)
                } else {
                    parent
                };
                if rules::destination(&self.world.inventory, parent) {
                    if let aurora_net::inventory::operations::NewItem::Wearable(kind) = kind {
                        match crate::world::inventory::wearable::create_with_permissions(
                            kind,
                            &name,
                            self.world.agent_id,
                            self.settings.inventory.creation_permissions.wearables.permissions(),
                        ) {
                            Ok(data) => self.send(NetCommand::CreateInventoryWearable {
                                parent,
                                kind,
                                name,
                                data,
                                permissions: None,
                            }),
                            Err(reason) => {
                                if let Some(st) = self.document_state(editor) {
                                    st.message = reason;
                                }
                            }
                        }
                    } else {
                        self.send(NetCommand::CreateInventoryItem {
                            parent,
                            kind,
                            name,
                            permissions: None,
                        });
                    }
                }
            }
            InvAction::PrepareOutfit(folder) => {
                for command in self
                    .appearance_ui
                    .prepare_contents(&mut self.world.inventory, self.world.agent_id, folder)
                {
                    self.send(command);
                }
            }
            InvAction::Appearance(action) => {
                let asked = removed_items(&action);
                self.inventory_ui.message.clear();
                self.apply_appearance_action(action);
                if !asked.is_empty() && !self.inventory_ui.message.is_empty() {
                    let reason = self.inventory_ui.message.clone();
                    self.inventory_ui.detach_refused(&asked, &reason);
                }
            }
            InvAction::Animation { asset, local, start } => {
                if start {
                    self.inventory_ui.open_animation(&self.egui_ctx, &self.world.inventory, asset);
                }
                self.play_preview_animation(asset, local, start);
            }
            InvAction::Sound(asset) => {
                self.record_library_asset(asset, 1);
                self.scene.sounds.want(asset);
                self.scene.sounds.play_ui(self.audio_engine.as_ref(), asset);
            }
            // the preview pane's notecard text, asked once and kept a while
            // (`ui::inventory::PaneText`), read under the window's rule
            InvAction::PaneText(id) => {
                use crate::ui::inventory::PaneText;
                let Some(key) = crate::ui::inventory::pane_key(&self.world.inventory, id, self.world.god_level) else {
                    return;
                };
                if self.inventory_ui.pane_texts.contains_key(&key) {
                    return;
                }
                let (original, asset, readable) = key;
                let item = self.world.inventory.items.get(&original).cloned();
                let texts = std::sync::Arc::make_mut(&mut self.inventory_ui.pane_texts);
                // the texts read go, the ones on their way stay for their
                // answer (`inventory_preview` keeps only an awaited one)
                if texts.len() >= 32 {
                    texts.retain(|_, text| *text == PaneText::Loading);
                }
                match item {
                    Some(_) if readable && asset.is_nil() => {
                        texts.insert(key, PaneText::Text(String::new()));
                    }
                    Some(it) if readable => {
                        texts.insert(key, PaneText::Loading);
                        self.send(NetCommand::PreviewInventoryItem(it));
                    }
                    _ => {
                        texts.insert(
                            key,
                            PaneText::Unavailable(aurora_i18n::tr!("app-inventory-you-are-not-allowed-to-read-this-content").into()),
                        );
                    }
                }
            }
            InvAction::TriggerSound(asset) => {
                self.record_library_asset(asset, 1);
                self.send_sound_trigger(asset);
            }
            InvAction::WearCopy { item, replace } => self.wear_copy(item, replace),
            InvAction::EditEnvironment(id) => self.env_editor_load(id),
            InvAction::Preview(id, owner) => {
                let kind = self.world.inventory.items.get(&id).map(|it| it.asset_type);
                if kind.is_some_and(|kind| self.rlva_preview_refused(kind)) {
                    return;
                }
                if crate::ui::texture_library::catalogue::resource(&self.world.inventory, id).is_some() {
                    self.texture_library.open_preview(&self.egui_ctx, &self.world, id);
                    return;
                }
                if self.world.inventory.items.get(&id).is_some_and(|it| it.asset_type == 21) {
                    self.gesture_action(crate::ui::gestures::Action::Open(id));
                    return;
                }
                if let Some(f) = self.world.inventory.folders.get_mut(&id) {
                    f.state = crate::world::inventory::FetchState::Unknown;
                    self.world.inventory.request(id);
                } else if let Some(it) = self.world.inventory.items.get(&id).cloned() {
                    if Some(it.id) == crate::shape_editor::worn_shape(&self.world) {
                        self.open_shape_editor(it.id);
                        return;
                    }
                    if Some(it.id) == crate::physics_editor::worn_physics(&self.world) {
                        self.open_physics_editor(it.id);
                        return;
                    }
                    if matches!(it.asset_type, 7 | 10) && rules::held(&self.world.inventory, &it) & rules::COPY != 0 {
                        self.record_library_use(id);
                    }
                    if it.asset_type == 10 {
                        let pane = self.inventory_pane(editor);
                        pane.preview = pane.preview.filter(|preview| *preview != id);
                        self.open_script_from(
                            aurora_net::scripts::ScriptTarget {
                                object: Uuid::nil(),
                                item: id,
                            },
                            owner,
                        );
                        return;
                    }
                    let ctx = self.egui_ctx.clone();
                    if !self.inventory_pane(editor).open_document(&ctx, id, it.asset_type, owner) {
                        return;
                    }
                    // any god reads any (LLPreviewNotecard::loadAsset: isGodlike())
                    if matches!(it.asset_type, 7 | 10)
                        && self.world.god_level == 0
                        && rules::held(&self.world.inventory, &it) & rules::COPY == 0
                    {
                        self.inventory_preview(
                            id,
                            it.asset_id,
                            Err(aurora_i18n::tr!("app-inventory-you-are-not-allowed-to-read-this-content").into()),
                        );
                    } else if it.asset_id.is_nil() && matches!(it.asset_type, 7 | 10) {
                        self.inventory_preview(
                            id,
                            it.asset_id,
                            Ok(if it.asset_type == 10 {
                                "default\n{\n    state_entry()\n    {\n        llSay(0, \"Hello, Avatar!\");\n    }\n}\n"
                                    .as_bytes()
                                    .to_vec()
                            } else {
                                Vec::new()
                            }),
                        );
                    } else if matches!(it.asset_type, 7 | 10 | 21 | 56) {
                        self.send(NetCommand::PreviewInventoryItem(it));
                    }
                }
            }
            InvAction::SaveContent { editor, item, text, close } => {
                let allowed = crate::world::inventory::preview::can_edit(&self.world.inventory, item, self.world.god_level);
                let kind = self.world.inventory.items.get(&item).map_or(-1, |it| it.asset_type);
                let busy = self.inventory_ui.preview == Some(item) && self.inventory_ui.save_pending
                    || self.dual_inventory_ui.preview == Some(item) && self.dual_inventory_ui.save_pending
                    || self
                        .inventory_ui
                        .windows
                        .iter()
                        .any(|w| w.state.preview == Some(item) && w.state.save_pending);
                let st = self.document_state(editor);
                let Some(st) = st.filter(|st| st.preview == Some(item)) else {
                    return;
                };
                if !allowed {
                    st.preview_message = aurora_i18n::tr!("notecard-edit-denied").into();
                    st.close_after_save = false;
                    return;
                }
                if busy {
                    st.preview_message = aurora_i18n::tr!("notecard-saving").into();
                    return;
                }
                let request = Uuid::new_v4();
                match st.start_content_save(request, kind, text, close) {
                    Ok(data) => self.send(NetCommand::SaveInventoryContent {
                        request,
                        item,
                        asset_type: kind,
                        lua: kind == 10
                            && self
                                .world
                                .inventory
                                .items
                                .get(&item)
                                .is_some_and(|it| aurora_net::scripts::is_slua_item(it.flags)),
                        data,
                    }),
                    Err(reason) => st.preview_message = reason,
                }
            }
            InvAction::Embedded {
                editor,
                notecard,
                marker,
                copy,
            } => {
                self.open_notecard_attachment(editor, notecard, marker, copy, Uuid::nil());
            }
            InvAction::Environment(asset, flags) => {
                if let Some(kind) = crate::world::env_select::SettingsKind::from_flags(flags) {
                    self.world.eep.request_local_item(asset, kind);
                }
            }
            InvAction::EnvironmentParcel(item) => self.inventory_environment_parcel(item),
            InvAction::EnvironmentSaveParcel(asset, flags) => {
                if let Some(kind) = crate::world::env_select::SettingsKind::from_flags(flags) {
                    self.world.eep.request_local(asset, kind);
                    self.world.save_parcel_environment();
                }
            }
            InvAction::Marketplace(item, command) => self.inventory_marketplace_command(item, command),
            InvAction::ShowMain(item) => {
                let inv = &self.world.inventory;
                let pane = pane_of(&mut self.inventory_ui, &mut self.dual_inventory_ui, editor);
                pane.show_original(inv, item);
                ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
            }
            InvAction::FindLinks(item) => {
                self.inventory_pane(editor).find_links(item);
                ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
            }
            InvAction::MarketplacePaste { to, ids, copy } => self.paste_marketplace_inventory(to, ids, copy),
            InvAction::ExportTextures { items, png } => self.texture_library.begin_exports(&self.egui_ctx, &self.world, items, png),
            InvAction::WearLibrary { item, replace, point } => self.wear_copy_at(item, replace, point),
            InvAction::WearSelection { items, replace, point } => self.wear_selection(items, replace, point),
            InvAction::RefreshAttachment(item) => {
                if let Some(id) = self
                    .world
                    .worn_attachment(&item)
                    .and_then(|index| self.world.objects.get(index))
                    .map(|object| object.full_id)
                {
                    self.refresh_object_textures(id);
                }
            }
            InvAction::Restore(id) => {
                if let Some(it) = self.world.inventory.items.get(&id).cloned() {
                    if !rules::restorable(&it, self.world.home_grid.is_some()) {
                        // CantRestoreToWorldNoCopy
                        self.world.notifications.push(
                            crate::world::notifications::Kind::Alert,
                            aurora_i18n::tr!("ui-inventory-context-return-to-last-location"),
                            aurora_i18n::tr!("ui-inventory-restore-no-copy"),
                            crate::world::notifications::Data::None,
                        );
                        return;
                    }
                    self.send(NetCommand::RestoreInventoryObject(it));
                }
            }
            InvAction::Share { items, residents } => {
                // dropped on the conversation of its one resident, or given
                // another way (`InventoryUi::share_in_session`)
                let in_session = self.inventory_ui.share_in_session.take();
                for resident in &residents {
                    if in_session == Some(*resident) && residents.len() == 1 {
                        self.inventory_ui.offers_in_session.insert(*resident);
                    } else {
                        self.inventory_ui.offers_in_session.remove(resident);
                    }
                }
                let worn = crate::ui::appearance::items::worn_labels(&self.world).into_keys().collect();
                let roots = rules::roots(&self.world.inventory, &items);
                let mut blocked = false;
                for &resident in &residents {
                    if resident == self.world.agent_id || resident.is_nil() {
                        continue;
                    }
                    if !self.world.rlva.allows("share", &resident.to_string()) {
                        blocked = true;
                        continue;
                    }
                    for &id in &roots {
                        match rules::offer_for_residents(&self.world.inventory, id, &worn, residents.len()) {
                            Ok(bucket) => {
                                // the Chat Service boundary before it leaves (#4891)
                                let context = self.world.inventory_offer_context(resident);
                                let command = self.world.inventory.begin_offer(
                                    self.world.login.as_ref().map(|l| l.session_id),
                                    resident,
                                    id,
                                    bucket,
                                    context,
                                );
                                match command {
                                    Ok(command) => {
                                        if matches!(command, NetCommand::CheckInventoryOffer { .. }) {
                                            self.offer_feedback(crate::world::inventory::outgoing::Feedback::Checking);
                                        }
                                        self.send(command);
                                    }
                                    Err(reason) => self.offer_feedback(reason),
                                }
                            }
                            Err(reason) => self.inventory_ui.message = reason,
                        }
                    }
                }
                if blocked {
                    self.world
                        .system_notice(aurora_i18n::tr!("rlva-blocked"), crate::world::notice_topics::Topic::Warning);
                }
            }
            // asked from a name the inventory shows (`ui::inventory::resident_scopes`:
            // a hidden owner or creator is no link), or from a calling card
            InvAction::Profile(id) => self.profile_ui.open_in(&mut self.world, crate::world::names::NameScope::Roster, id),
            InvAction::AboutLandmark(item, asset) => self.show_place_profile(crate::world::place_details::Source::Landmark { item, asset }),
            InvAction::CopyLandmarkSlurl(asset) => {
                self.world
                    .landmarks
                    .request_action(asset, crate::world::landmarks::Action::CopySlurl, Instant::now());
            }
            InvAction::ShowLandmarkOnMap(asset) => {
                self.world
                    .landmarks
                    .request_action(asset, crate::world::landmarks::Action::ShowOnMap, Instant::now());
            }
            InvAction::ThumbnailCopied { item, asset, clipboard } => {
                self.inventory_ui.clear_clipboard();
                self.dual_inventory_ui.clear_clipboard();
                self.thumbnail_copied(item, asset, clipboard);
            }
            InvAction::Thumbnail { request, item, input } => self.inventory_image_action(request, item, input),
            InvAction::TeleportLandmark(_) => {}
            InvAction::Gesture(action) => self.gesture_action(action),
        }
    }

    pub(super) fn inventory_result(&mut self, request: Uuid, result: Result<aurora_net::inventory::operations::Reply, String>) {
        if let Some(refresh) = self.inventory_ui.finish_copy(request, result.is_ok()) {
            // the copies arrived: the step holds them now
            let created = result.as_ref().map(|reply| reply.created.clone()).unwrap_or_default();
            self.world.inventory.changed(request, result.is_ok(), &created);
            if let Err(reason) = result {
                self.inventory_ui.message = reason;
                for id in refresh {
                    if let Some(folder) = self.world.inventory.folders.get(&id) {
                        self.world.inventory.queue.push((id, folder.library));
                    }
                }
            }
            for w in &mut self.inventory_ui.windows {
                w.state.message.clone_from(&self.inventory_ui.message);
            }
            return;
        }
        if self.inventory_ui.pending != Some(request) {
            return;
        }
        let editor = self.inventory_mutation_editor.unwrap_or_default();
        let thumbnail_upload = self.inventory_images.contains_request(request);
        let mut result = match result {
            Ok(reply) if !reply.copies.is_empty() => {
                self.world.inventory.remove(&reply.removed);
                self.world.inventory.apply(reply.contents.clone());
                self.world.inventory.created_folders(reply.folders.clone());
                let inv = &self.world.inventory;
                let pane = pane_of(&mut self.inventory_ui, &mut self.dual_inventory_ui, editor);
                if let Some(id) = pane.created_selection.and_then(|id| reply.created.get(&id)) {
                    pane.show_created(inv, *id);
                }
                self.inventory_ui.watch_copy(request, &reply);
                self.world.inventory.undo.created(request, &reply.created);
                self.send(NetCommand::FinishInventoryCopies {
                    request,
                    reply: Box::new(reply),
                });
                return;
            }
            result => result,
        };
        self.inventory_ui.finish_bulk_permissions(result.as_ref().err().map(String::as_str));
        // moves the server did not show at their place: the batch is
        // answered as refused (its entries counted once seen there)
        let unconfirmed = result
            .as_ref()
            .is_ok_and(|reply| !reply.unconfirmed.is_empty())
            .then(|| aurora_i18n::tr!("inventory-operations-the-server-did-not-confirm-every-change-the-folders"));
        // unconfirmed entries the server's answer carries no record of: their
        // place is not known (the inventory shows them where they were only
        // sent), so Auto-sort puts them back where they were until it knows
        let unread: Vec<Uuid> = result.as_ref().map_or_else(
            |_| Vec::new(),
            |reply| {
                reply
                    .unconfirmed
                    .iter()
                    .copied()
                    .filter(|id| !reply.moved_items.iter().any(|it| it.id == *id) && !reply.moved_folders.iter().any(|f| f.id == *id))
                    .collect()
            },
        );
        let error = result.as_ref().err().map(String::as_str).or(unconfirmed);
        self.inventory_ui
            .finish_sorter(request, error, result.is_ok().then_some(unread.as_slice()));
        self.dual_inventory_ui
            .finish_sorter(request, error, result.is_ok().then_some(unread.as_slice()));
        self.dual_inventory_ui
            .finish_bulk_permissions(result.as_ref().err().map(String::as_str));
        self.inventory_ui
            .finish_delete(request, result.is_ok(), result.as_ref().is_ok_and(|reply| reply.moves_queued));
        self.dual_inventory_ui
            .finish_delete(request, result.is_ok(), result.as_ref().is_ok_and(|reply| reply.moves_queued));
        self.inventory_ui.finish_mutation(result.is_ok());
        if result.as_ref().is_ok_and(|reply| reply.moves_queued) {
            self.inventory_ui.moves_queued_notice();
        }
        if thumbnail_upload {
            self.finish_inventory_image_upload(request, result.as_ref().err().cloned());
        } else {
            self.finish_inventory_image(request, result.as_ref().err().cloned());
        }
        if let Ok(reply) = &mut result {
            self.world.inventory.remove(&reply.removed);
            self.world.inventory.apply(std::mem::take(&mut reply.contents));
            self.world.inventory.created_folders(std::mem::take(&mut reply.folders));
        }
        // the history and the Trash's origins keep what the server accepted,
        // once the inventory holds it
        let created = result.as_ref().map(|reply| reply.created.clone()).unwrap_or_default();
        self.world.inventory.changed(request, result.is_ok(), &created);
        // entries read back one by one (Auto-sort): placed as the server has
        // them, no folder read again
        if let Ok(reply) = &mut result
            && (!reply.moved_folders.is_empty() || !reply.moved_items.is_empty())
        {
            self.world
                .inventory
                .server_updated(std::mem::take(&mut reply.moved_folders), std::mem::take(&mut reply.moved_items));
        }
        match &result {
            Ok(_) => {
                if crate::world::appearance::cof(&self.world.inventory).is_some_and(|id| self.inventory_ui.pending_refresh.contains(&id)) {
                    let sync = crate::world::appearance::sync_plan_keeping(
                        &self.world.inventory,
                        self.world.agent_id,
                        &self.world.outfit_attachment_items(),
                        self.bridge_runtime.item(),
                    );
                    for cmd in sync.commands {
                        self.send(cmd);
                    }
                    self.world
                        .outfit
                        .wear_when_known(sync.unknown, self.world.agent_id, std::time::Instant::now());
                }
                if self.inventory_ui.consume_clipboard {
                    self.inventory_ui.cancel_cut();
                }
            }
            Err(_) => {
                // A multi-operation request can partially succeed. Re-read parents
                // before another mutation instead of restoring speculative state.
                for id in &self.inventory_ui.pending_refresh {
                    if let Some(f) = self.world.inventory.folders.get_mut(id) {
                        f.state = crate::world::inventory::FetchState::Unknown;
                    }
                    self.world.inventory.request(*id);
                }
            }
        }
        let places_folder = finish_inventory_feedback(
            pane_of(&mut self.inventory_ui, &mut self.dual_inventory_ui, editor),
            &mut self.places_ui,
            request,
            &self.world.inventory,
            result.as_ref().map(|reply| &reply.created).map_err(String::as_str),
            thumbnail_upload,
        );
        if places_folder && let Err(reason) = result {
            self.world.system_message(reason);
        }
        self.inventory_ui.consume_clipboard = false;
        self.inventory_ui.pending_refresh.clear();
        self.inventory_ui.created_selection = None;
        self.dual_inventory_ui.created_selection = None;
        self.inventory_ui.created_in_all = false;
        self.dual_inventory_ui.created_in_all = false;
        self.inventory_ui.created_rename = false;
        self.dual_inventory_ui.created_rename = false;
        self.inventory_mutation_editor = None;
        for w in &mut self.inventory_ui.windows {
            // the folder window that made the change keeps its own message
            if !places_folder && w.id != editor {
                w.state.message.clone_from(&self.inventory_ui.message);
            }
            w.state.created_selection = None;
            w.state.created_in_all = false;
            w.state.created_rename = false;
        }
    }

    pub(super) fn inventory_preview(&mut self, item: Uuid, asset: Uuid, result: Result<Vec<u8>, String>) {
        if self.world.inventory.items.get(&item).is_none_or(|it| it.asset_id != asset) {
            // saved or gone since: the pane's wait for this text ends
            let key = (item, asset, true);
            if self.inventory_ui.pane_texts.get(&key) == Some(&crate::ui::inventory::PaneText::Loading) {
                std::sync::Arc::make_mut(&mut self.inventory_ui.pane_texts).remove(&key);
            }
            return;
        }
        let key = (item, asset, true);
        if self.inventory_ui.pane_texts.get(&key) == Some(&crate::ui::inventory::PaneText::Loading) {
            use crate::ui::inventory::PaneText;
            let text = match &result {
                Ok(data) => {
                    crate::world::inventory::preview::text(7, data).map_or_else(PaneText::Unavailable, |(text, _)| PaneText::Text(text))
                }
                Err(reason) => PaneText::Unavailable(reason.clone()),
            };
            std::sync::Arc::make_mut(&mut self.inventory_ui.pane_texts).insert(key, text);
        }
        if self.env_editor.loading == Some(item) {
            self.env_editor_asset(item, result);
            return;
        }
        if self.day_editor_asset(item, &result) {
            return;
        }
        let kind = self.world.inventory.items.get(&item).map_or(-1, |it| it.asset_type);
        let editable = crate::world::inventory::preview::can_edit(&self.world.inventory, item, self.world.god_level);
        if self.inventory_ui.preview == Some(item) {
            self.inventory_ui.load_document(kind, editable, &result);
        }
        if self.dual_inventory_ui.preview == Some(item) {
            self.dual_inventory_ui.load_document(kind, editable, &result);
        }
        for window in &mut self.inventory_ui.windows {
            if window.state.preview == Some(item) {
                window.state.load_document(kind, editable, &result);
            }
        }
    }

    pub(super) fn inventory_content_saved(&mut self, request: Uuid, item: Uuid, result: Result<aurora_net::inventory::InvItem, String>) {
        let error = result.as_ref().err().map(String::as_str);
        self.inventory_ui.finish_content_save(request, error);
        self.dual_inventory_ui.finish_content_save(request, error);
        for w in &mut self.inventory_ui.windows {
            w.state.finish_content_save(request, error);
        }
        if let Ok(it) = result {
            // Servers can replace the inventory item when embedded permissions
            // change. Follow the returned ID rather than retaining a broken editor.
            if it.id != item {
                if self.inventory_ui.preview == Some(item) {
                    self.inventory_ui.preview = Some(it.id);
                }
                if self.dual_inventory_ui.preview == Some(item) {
                    self.dual_inventory_ui.preview = Some(it.id);
                }
                for w in &mut self.inventory_ui.windows {
                    if w.state.preview == Some(item) {
                        w.state.preview = Some(it.id);
                    }
                }
                self.world.inventory.remove(&[item]);
            }
            self.world.inventory.add_items(vec![it.clone()]);
            if it.asset_type == 7 {
                // The simulator may rewrite embedded inventory records.
                // load_document protects any drafts in the other windows.
                self.send(NetCommand::PreviewInventoryItem(it));
            }
        }
    }

    /// A Library wearable double-clicked: LLAppearanceMgr::wearItemsOnAvatar
    /// copies it into the inventory (copy_inventory_item, the server's default
    /// folder of its type) and wears the copy once it arrives (wear_on_avatar_cb).
    fn wear_copy(&mut self, item: Uuid, replace: bool) {
        self.wear_copy_at(item, replace, 0);
    }

    fn wear_copy_at(&mut self, item: Uuid, replace: bool, point: u8) {
        self.wear_selection(vec![item], replace, point);
    }

    fn wear_selection(&mut self, items: Vec<Uuid>, replace: bool, point: u8) {
        let group_id = Uuid::new_v4();
        let mut group = ui::inventory::WearCopyGroup {
            replace,
            point,
            items: vec![None; items.len()],
            pending: 0,
            failed: false,
        };
        let mut copies = Vec::new();
        for (index, item) in items.into_iter().enumerate() {
            let Some(info) = self.world.inventory.items.get(&item) else {
                return;
            };
            if crate::world::inventory::actions::library(&self.world.inventory, item) {
                let request = Uuid::new_v4();
                copies.push((
                    request,
                    index,
                    aurora_net::inventory::operations::CopyItem {
                        item,
                        owner: info.owner,
                        parent: Uuid::nil(),
                        name: String::new(),
                    },
                ));
                group.pending += 1;
            } else {
                group.items[index] = Some(item);
            }
        }
        if group.pending == 0 {
            self.apply_appearance_action(crate::world::appearance::Action::WearItems {
                items: group.items.into_iter().flatten().collect(),
                replace,
                point,
            });
            return;
        }
        self.inventory_ui.wear_copy_groups.insert(group_id, group);
        for (request, index, copy) in copies {
            self.inventory_ui.wear_copies.insert(request, (group_id, index));
            self.send(NetCommand::CopyInventoryItem { request, copy });
        }
    }

    /// wear_on_avatar_cb: the copy arrived, it is worn like any inventory item.
    pub(super) fn wear_copied(&mut self, request: Uuid, result: Result<aurora_net::inventory::InvItem, String>) {
        let Some((group_id, index)) = self.inventory_ui.wear_copies.remove(&request) else {
            return;
        };
        let Some(group) = self.inventory_ui.wear_copy_groups.get_mut(&group_id) else {
            return;
        };
        group.pending = group.pending.saturating_sub(1);
        match result {
            Ok(it) => {
                let item = it.id;
                log::info!("library copy arrived, wearing it: {item} in {}", it.parent);
                // the server's inventory update may follow this callback
                self.world.inventory.add_items(vec![it]);
                group.items[index] = Some(item);
            }
            Err(reason) => {
                self.inventory_ui.message = reason;
                group.failed = true;
            }
        }
        if group.pending == 0 {
            let group = self.inventory_ui.wear_copy_groups.remove(&group_id).expect("pending group");
            if !group.failed {
                self.apply_appearance_action(crate::world::appearance::Action::WearItems {
                    items: group.items.into_iter().flatten().collect(),
                    replace: group.replace,
                    point: group.point,
                });
            }
        }
    }

    pub(super) fn apply_appearance_action(&mut self, action: crate::world::appearance::Action) {
        self.apply_appearance_action_from(action, Uuid::nil());
    }

    pub(super) fn apply_appearance_action_from(&mut self, action: crate::world::appearance::Action, actor: Uuid) {
        match &action {
            crate::world::appearance::Action::ExportJson(folder) => {
                let result =
                    crate::world::outfit_backup::Backup::capture(&self.world.inventory, *folder, &self.world.outfit_attachment_points());
                match result {
                    Ok(backup) => self.appearance_ui.json.export(&self.egui_ctx, &self.world, backup),
                    Err(reason) => self.appearance_ui.message = reason,
                }
                return;
            }
            crate::world::appearance::Action::PickJson => {
                self.appearance_ui.json.import(&self.egui_ctx, &self.world);
                return;
            }
            _ => {}
        }
        let allow_recovery = self
            .appearance_ui
            .pending
            .is_none_or(|(request, _)| self.world.attachment_inventory.owns(request));
        let asked = removed_items(&action);
        let (detach, action) = self.world.recover_attachment_removal(action, allow_recovery);
        let recovered = !detach.is_empty();
        for command in detach {
            self.send_from(command, actor);
        }
        if recovered {
            // what the outfit update still has to take off was not detached here
            let left = action.as_ref().map(removed_items).unwrap_or_default();
            let detached: Vec<_> = asked.into_iter().filter(|id| !left.contains(id)).collect();
            self.inventory_ui.take_off_sent(&detached);
        }
        let Some(action) = action else {
            if recovered {
                self.inventory_ui.message.clear();
                self.appearance_ui.message.clear();
            }
            return;
        };
        if let crate::world::appearance::Action::ShowOriginal(id) = action {
            // show_item_original (llinventoryfunctions.cpp) refuses @showinv
            // before opening Inventory or changing its selection and filters.
            if !self.world.rlva.has("showinv") {
                ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
                self.inventory_ui.show_original(&self.world.inventory, id);
            }
            return;
        }
        if let crate::world::appearance::Action::Gesture(ids, on) = action {
            self.gesture_action(crate::ui::gestures::Action::Active(ids, on));
            return;
        }
        if let crate::world::appearance::Action::Favorite(id) = action {
            if let Some(it) = self.world.inventory.items.get(&id)
                && self.appearance_ui.favorite_pending.insert(id)
            {
                self.send(NetCommand::SetInventoryFavorite {
                    item: id,
                    favorite: !it.favorite,
                });
            }
            return;
        }
        // the groups of My Outfits are plain inventory folders
        if let crate::world::appearance::Action::Folders(change) = action {
            self.apply_inventory_action(crate::ui::inventory::InvAction::Edit(change));
            return;
        }
        match action {
            crate::world::appearance::Action::OutfitImage(id) => {
                self.inventory_ui.thumbnail.open(id);
                return;
            }
            crate::world::appearance::Action::OutfitSnapshot(id) => {
                self.outfit_snapshot(id);
                return;
            }
            crate::world::appearance::Action::OutfitPortrait(id) => {
                self.open_outfit_portrait(id, super::outfit_portrait::Kind::Studio);
                return;
            }
            crate::world::appearance::Action::OutfitPhotoMode(id) => {
                self.open_outfit_portrait(id, super::outfit_portrait::Kind::Viewfinder);
                return;
            }
            crate::world::appearance::Action::OutfitBatch(outfits, folder) => {
                self.open_outfit_batch(outfits, folder);
                return;
            }
            _ => {}
        }
        if self.appearance_ui.pending.is_some() {
            return;
        }
        if let crate::world::appearance::Action::Category(id, update) = action {
            self.appearance_ui.saved_new = false;
            // An old-style outfit holds originals, not links: like
            // LLAppearanceMgr::getCanRemoveOutfit (Second Life viewer,
            // indra/newview/llappearancemgr.cpp) it stays while one of them
            // is worn or is an active gesture, or while RLVa locks it. The
            // menu follows the same rule; asked again as the request is sent.
            let blocked = matches!(update, aurora_net::outfits::categories::Update::Trash(_))
                && crate::ui::appearance::items::outfit_delete_refused(&self.world, id);
            // rename_category (Firestorm, indra/newview/llinventoryfunctions.cpp)
            // asks again as the name is sent: a lock may have come with the
            // dialog open.
            let name_kept = matches!(update, aurora_net::outfits::categories::Update::Rename(_))
                && !self.world.rlva_folder_renameable(id, uuid::Uuid::nil());
            let plan = if name_kept {
                Err(aurora_i18n::tr!("rlva-blocked").into())
            } else if blocked {
                Err(aurora_i18n::tr!("world-appearance-an-outfit-holding-worn-or-locked-items-cannot-be-deleted").into())
            } else {
                crate::world::appearance::category_plan(&self.world.inventory, id, update)
            };
            match plan {
                Ok(change) => {
                    let request = uuid::Uuid::new_v4();
                    self.appearance_ui.pending = Some((request, false));
                    // (the outfit's folder alone, its trash included: one that
                    // holds worn originals is refused above)
                    self.appearance_ui.pending_keeps_worn = true;
                    self.appearance_ui.message.clear();
                    self.send(NetCommand::UpdateOutfitCategory { request, change });
                }
                Err(reason) => {
                    self.inventory_ui.message.clone_from(&reason);
                    self.appearance_ui.message = reason;
                    self.reload_outfit();
                }
            }
            return;
        }
        self.appearance_ui.saved_new = matches!(
            &action,
            crate::world::appearance::Action::Save(Some(_))
                | crate::world::appearance::Action::SaveIn(..)
                | crate::world::appearance::Action::ImportJson { .. }
        );
        // RLVa: a link is worn by its own folder's locks (rlva_note_wear_entry)
        self.world.rlva_note_wear_request(&action);
        let mut attachments = crate::world::appearance::attachments_for_action(&self.world.inventory, self.world.agent_id, &action);
        // RLVa: rez_attachment takes the point the names give while a point
        // is locked (Wear, Add, a drop on the avatar; not an outfit)
        if matches!(
            action,
            crate::world::appearance::Action::WearItem { .. }
                | crate::world::appearance::Action::WearItems { .. }
                | crate::world::appearance::Action::Add(_)
        ) {
            for attachment in &mut attachments {
                attachment.point = self.world.rlva_rez_point(attachment.item_id, attachment.point);
            }
        }
        match crate::world::appearance::plan(&self.world.inventory, action, &self.world.outfit_attachment_points()) {
            Ok((change, sync)) => {
                let request = uuid::Uuid::new_v4();
                self.appearance_ui.pending = Some((request, sync));
                // (links deleted from a saved outfit; a wear has no `cof` part,
                // its folder is the Current Outfit)
                self.appearance_ui.pending_keeps_worn = !crate::world::appearance::changes_current_outfit(&self.world.inventory, &change);
                self.appearance_ui.pending_actor = actor;
                self.appearance_ui.attachments = attachments;
                self.appearance_ui.worn_before = self.world.outfit_attachment_items();
                self.appearance_ui.message.clear();
                let mut command = NetCommand::UpdateOutfit { request, change };
                // An attachment the outfit write left out must not reach the
                // rez that follows: RLVa would refuse it as a whole.
                let dropped = self.world.rlva_prepare_outfit(&mut command, actor);
                self.appearance_ui.attachments.retain(|a| !dropped.contains(&a.item_id));
                if !self.world.rlva_allows_command(&command, actor) {
                    self.appearance_ui.pending = None;
                    self.appearance_ui.rlva_refused = true;
                    self.appearance_ui.attachments.clear();
                } else if let NetCommand::UpdateOutfit { change, .. } = &mut command {
                    crate::world::appearance::defer_attachment_links(
                        &self.world.inventory,
                        change,
                        &self.appearance_ui.worn_before,
                        &mut self.appearance_ui.attachments,
                        self.world.agent_id,
                    );
                }
                self.send_from(command, actor);
            }
            Err(reason) => {
                self.inventory_ui.message.clone_from(&reason);
                self.appearance_ui.message = reason;
                self.reload_outfit();
            }
        }
    }

    /// A refused outfit change asks again for the current outfit, the
    /// outfits and their missing link targets (`AppearanceUi::reload`):
    /// "still loading" lasts until they arrive, not for the session.
    fn reload_outfit(&mut self) {
        let worn = self.world.outfit_attachment_items();
        for command in self.appearance_ui.reload(&mut self.world.inventory, self.world.agent_id, &worn) {
            self.send(command);
        }
    }

    /// Ctrl+C, Ctrl+X or Ctrl+V of Appearance, on the inventory's clipboard:
    /// a paste goes through the inventory's paste, outfit rules included.
    pub(super) fn appearance_clipboard(&mut self, ctx: &egui::Context, request: ui::appearance::ClipboardRequest) {
        let facts = ui::inventory::Facts::from_world(&self.world, self.appearance_ui.pending.is_some());
        self.inventory_ui.message.clear();
        let actions = ui::inventory::appearance_clipboard(
            ctx,
            &self.world.inventory,
            &mut self.inventory_ui,
            &self.settings.inventory,
            &facts,
            request,
        );
        self.appearance_ui.message.clone_from(&self.inventory_ui.message);
        for action in actions {
            self.apply_inventory_action(action);
        }
    }
}

/// The items an outfit action takes off.
fn removed_items(action: &crate::world::appearance::Action) -> Vec<Uuid> {
    match action {
        crate::world::appearance::Action::Remove(item) => vec![*item],
        crate::world::appearance::Action::RemoveItems(items) | crate::world::appearance::Action::Force { remove: items, .. } => {
            items.clone()
        }
        _ => Vec::new(),
    }
}

/// `App::inventory_pane` for a caller that also borrows another field.
fn pane_of<'a>(
    main: &'a mut crate::ui::inventory::InventoryUi,
    dual: &'a mut crate::ui::inventory::InventoryUi,
    editor: Uuid,
) -> &'a mut crate::ui::inventory::InventoryUi {
    if editor == ui::inventory::DUAL_PANE {
        return dual;
    }
    // An open list window (a folder's tree, the additional window) gets what
    // it asked for itself, such as the folder it created (#4700). A closed
    // one still drawing a dialog lets the main window answer, where its
    // message is seen (as `begin_delete` skips closed windows).
    match main.windows.iter().position(|w| !editor.is_nil() && w.id == editor && w.open) {
        Some(index) => main.windows[index].state.as_mut(),
        None => main,
    }
}

/// The shared mutation lock does not make a Places creation an Inventory
/// pane action. A matching Places reply owns its selection and error notice.
fn finish_inventory_feedback(
    pane: &mut ui::inventory::InventoryUi,
    places: &mut ui::places::PlacesUi,
    request: Uuid,
    inv: &crate::world::inventory::Inventory,
    result: Result<&std::collections::HashMap<Uuid, Uuid>, &str>,
    thumbnail_upload: bool,
) -> bool {
    if places.finish_legacy_folder_creation(request, inv, result) {
        return true;
    }
    match result {
        Ok(created) => {
            pane.finish_created(inv, created);
            pane.message.clear();
        }
        Err(reason) if !thumbnail_upload => pane.message = reason.to_owned(),
        Err(_) => {}
    }
    false
}

/// Whether `change` is a New Folder whose name opens for editing
/// (`InventoryUi::take_new_folder`): its mark is taken from the pane that
/// sent it, or from the main window, which holds the marks of a folder
/// window closed while the Marketplace listings asked about the change
/// (`keep_windows`), still there if that window was opened again.
fn take_new_folder(
    main: &mut crate::ui::inventory::InventoryUi,
    dual: &mut crate::ui::inventory::InventoryUi,
    editor: Uuid,
    change: &aurora_net::inventory::operations::Mutation,
) -> bool {
    pane_of(main, dual, editor).take_new_folder(change) || main.take_new_folder(change)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::inventory::{DUAL_PANE, InventoryUi};

    #[test]
    fn places_folder_creation_feedback_does_not_change_inventory_selection_or_message() {
        use crate::world::inventory::Inventory;
        use std::collections::HashMap;

        let id = Uuid::from_u128;
        let mut pane = InventoryUi::default();
        let mut places = ui::places::PlacesUi::default();
        let inv = Inventory::default();
        pane.selected = Some(id(1));
        pane.selection.insert(id(1));
        pane.selection.insert(id(5));
        let selection = pane.selection.clone();
        pane.message = "existing inventory message".into();
        // Even if a pane has a creation mark, this request does not own it.
        pane.created_selection = Some(id(2));
        places.expect_legacy_folder(id(10), id(2));
        let created = HashMap::from([(id(2), id(3))]);
        assert!(finish_inventory_feedback(&mut pane, &mut places, id(10), &inv, Ok(&created), false));
        assert_eq!(pane.selected, Some(id(1)));
        assert_eq!(pane.selection, selection);
        assert_eq!(pane.message, "existing inventory message");
        places.expect_legacy_folder(id(11), id(4));
        assert!(finish_inventory_feedback(
            &mut pane,
            &mut places,
            id(11),
            &inv,
            Err("server refused"),
            false
        ));
        assert_eq!(pane.selected, Some(id(1)));
        assert_eq!(pane.selection, selection);
        assert_eq!(pane.message, "existing inventory message");
        assert!(!finish_inventory_feedback(
            &mut pane,
            &mut places,
            id(12),
            &inv,
            Err("inventory error"),
            false
        ));
        assert_eq!(pane.message, "inventory error");
        assert!(!finish_inventory_feedback(
            &mut pane,
            &mut places,
            id(13),
            &inv,
            Ok(&created),
            false
        ));
        assert_eq!(pane.selected, Some(id(3)));
        assert_eq!(pane.selection, HashSet::from([id(3)]));
        assert!(pane.message.is_empty());
    }

    /// A New Folder's mark is found in its folder window, open, closed
    /// while the Marketplace listings asked about it (the window then gone,
    /// `keep_windows`), or opened again, and taken once.
    #[test]
    fn a_new_folder_keeps_its_mark_when_its_window_closes() {
        use crate::ui::inventory::{InventoryWindow, keep_windows};
        use aurora_net::inventory::operations::{Mutation, Operation};
        let (window, client) = (Uuid::from_u128(7), Uuid::from_u128(70));
        let change = Mutation {
            operations: vec![Operation::Folder {
                id: client,
                parent: Uuid::from_u128(1),
                name: "New Folder".into(),
                type_default: -1,
            }],
            ..Default::default()
        };
        for case in ["open", "closed", "opened again"] {
            let mut main = InventoryUi::default();
            let mut dual = InventoryUi::dual_pane();
            let mut state = InventoryUi::default();
            state.new_folders.insert(client);
            main.windows.push(InventoryWindow {
                id: window,
                root: Uuid::from_u128(1),
                additional: false,
                state: Box::new(state),
                open: case == "open",
            });
            // the end of the inventory's frame (`ui::inventory::show`)
            let mut windows = std::mem::take(&mut main.windows);
            keep_windows(&mut main, &mut windows);
            assert_eq!(windows.len(), usize::from(case == "open"), "{case}: a closed window is gone");
            if case == "opened again" {
                windows.push(InventoryWindow {
                    id: window,
                    root: Uuid::from_u128(1),
                    additional: false,
                    state: Box::default(),
                    open: true,
                });
            }
            main.windows = windows;
            if case == "open" {
                // the mark is the open window's, not the main window's
                assert!(
                    !take_new_folder(&mut main, &mut dual, Uuid::nil(), &change),
                    "the main window has none"
                );
            }
            assert!(take_new_folder(&mut main, &mut dual, window, &change), "{case}");
            assert!(!take_new_folder(&mut main, &mut dual, window, &change), "taken once, {case}");
        }
    }

    /// The main window's actions (nil editor) never reach the right pane,
    /// even before it was ever drawn; the right pane's reach only it.
    #[test]
    fn pane_actions_go_back_to_the_pane_that_sent_them() {
        let mut main = InventoryUi::default();
        let mut dual = InventoryUi::dual_pane();
        assert_ne!(main.ui_id, dual.ui_id, "the panes are told apart from the start");
        pane_of(&mut main, &mut dual, Uuid::nil()).message = "main".into();
        pane_of(&mut main, &mut dual, DUAL_PANE).message = "dual".into();
        assert_eq!((main.message.as_str(), dual.message.as_str()), ("main", "dual"));
        // an additional window's id is not the right pane's
        pane_of(&mut main, &mut dual, Uuid::from_u128(7)).message = "window".into();
        assert_eq!((main.message.as_str(), dual.message.as_str()), ("window", "dual"));
        // a folder window's change comes back to that window (#4700)
        main.open_folder_window(Uuid::from_u128(20));
        let folder_window = main.windows[0].id;
        pane_of(&mut main, &mut dual, folder_window).message = "folder".into();
        assert_eq!(main.windows[0].state.message, "folder");
        assert_eq!(main.message, "window");
        // closed, it may still draw a dialog: the main window answers for it
        main.windows[0].open = false;
        pane_of(&mut main, &mut dual, folder_window).message = "closed".into();
        assert_eq!(
            (main.message.as_str(), main.windows[0].state.message.as_str()),
            ("closed", "folder")
        );
    }
}
