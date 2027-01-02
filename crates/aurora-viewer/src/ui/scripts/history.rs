//! The Revisions window and the hand-off between the script editor and storage.

mod storage;

pub(crate) use storage::{STORE_ENTRY, Scope, disable_writes, enable_writes, flush as flush_storage, vault_lock, writes_disabled};

use storage::{List, Outcome, Revision};

use super::{
    Editor, editing,
    settings::{ColorRole, MAX_HISTORY_REVISIONS, ScriptSettings},
    syntax, view,
};
use crate::theme::Palette;
use crate::ui::fonts;
use crate::ui::scroll_area::ScrollArea;
use crate::ui::widgets::{self, Floater, Modal};
use aurora_i18n::tr;
use aurora_net::scripts::{CompileTarget, ScriptSaved, ScriptTarget};
use chrono::Datelike;
use crossbeam_channel::{Receiver, TryRecvError};
use egui::{Align, Context, FontId, Id, Layout, Rect, RichText, Sense, Ui, Vec2};
use std::{
    io,
    ops::Range,
    time::{Duration, Instant},
};
use uuid::Uuid;

const WINDOW: &str = "script_local_history";
const WINDOW_SIZE: Vec2 = Vec2::new(750.0, 500.0);

/// The line-number columns of the code preview, sized to the widest number
/// it shows so short scripts do not carry a wide empty gutter.
struct Gutter {
    width: f32,
    before: f32,
    after: f32,
    marker: f32,
}

impl Gutter {
    fn new(ui: &Ui, font: &FontId, color: egui::Color32, widest: usize, source: bool) -> Self {
        let measure = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color).size().x;
        let number = measure(&widest.to_string());
        // Spacing in character widths, so the gutter stays tight at any
        // editor font size.
        let ch = measure("0");
        let pad = ch * 0.75;
        let before = pad + number;
        if source {
            Gutter {
                width: before + pad,
                before,
                after: 0.0,
                marker: 0.0,
            }
        } else {
            let after = before + ch + number;
            let sign = measure("+");
            let marker = after + ch * 0.4 + sign / 2.0;
            Gutter {
                width: marker + sign / 2.0 + pad,
                before,
                after,
                marker,
            }
        }
    }
}

pub(super) struct Capture<'a> {
    pub ctx: &'a Context,
    pub scope: Scope,
    pub limit: usize,
}

#[derive(Default)]
pub(super) struct History {
    scope: Option<Scope>,
    target: Option<ScriptTarget>,
    open: bool,
    pending: Option<Receiver<io::Result<List>>>,
    reload_after_load: bool,
    writes: Vec<(Scope, Option<ScriptTarget>, Receiver<io::Result<()>>)>,
    list: Option<List>,
    generation_pending: Option<Receiver<io::Result<u64>>>,
    last_generation_check: Option<Instant>,
    selected: usize,
    source_view: bool,
    failed: bool,
    write_failed: bool,
    /// A write failed because the vault key is unavailable (no system
    /// wallet answers): the pending once-per-session notice, and
    /// whether it was already shown this session.
    key_unavailable: bool,
    key_notice_shown: bool,
    /// The scope whose last clear failed (in this session, or left
    /// unfinished by an earlier exit): retained across window closes,
    /// cleared only by a successful clear for that same scope.
    clear_failed_scope: Option<Scope>,
    /// A clear-incomplete marker being published on its own thread,
    /// ahead of the clear it belongs to.
    marker_pending: Option<(Scope, String, Receiver<io::Result<()>>)>,
    /// A confirmed clear waiting for its marker to land first.
    clear_after_marker: bool,
    restore_confirmation: Option<Uuid>,
    clear_confirmation: bool,
    preview: Preview,
    /// A document just restored into: the `Editors` selects its tab,
    /// which `History` cannot reach (`raise` alone only expands a
    /// window whose document is already displayed).
    pub(super) restored_target: Option<ScriptTarget>,
}

#[derive(Clone, Copy)]
enum Confirmation {
    Restore,
}

impl History {
    /// The scope new saves are recorded under, as last set by the app.
    pub(super) fn current_scope(&self) -> Option<Scope> {
        self.scope.clone()
    }

    /// The scope's clear epoch: only a clear moves it on, never a save.
    pub(super) fn clear_epoch_of(scope: &Scope) -> io::Result<u64> {
        storage::clear_epoch(scope)
    }

    pub fn set_scope(&mut self, scope: Option<Scope>) {
        if self.scope != scope {
            self.close();
            self.scope = scope;
            self.clear_confirmation = false;
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.target = None;
        self.pending = None;
        self.reload_after_load = false;
        self.list = None;
        self.generation_pending = None;
        self.last_generation_check = None;
        // A confirmed clear keeps its marker/intent outside the window
        // lifecycle: closing or switching targets must not drop it.
        self.restore_confirmation = None;
        self.preview = Preview::default();
    }

    pub fn open(&mut self, ctx: &Context, target: ScriptTarget) {
        if self.target != Some(target) {
            self.close();
        }
        self.target = Some(target);
        // A clear an earlier exit left unfinished stays visible until a
        // clear succeeds in this session; a failure already recorded in
        // this session is never overwritten by the stored marker.
        if self.scope.as_ref().is_some_and(storage::clear_incomplete) {
            self.clear_failed_scope = self.scope.clone();
        }
        self.selected = 0;
        self.restore_confirmation = None;
        widgets::open_floater(ctx, WINDOW, &mut self.open);
        self.refresh(ctx);
    }

    pub fn request_clear(&mut self) {
        self.clear_confirmation = self.scope.is_some();
    }

    fn refresh(&mut self, ctx: &Context) {
        let Some((scope, target)) = self.scope.clone().zip(self.target) else {
            return;
        };
        if self.pending.is_some() {
            // A load is already running: ask for one more after it lands
            // instead of queueing another read behind it.
            self.reload_after_load = true;
            return;
        }
        self.pending = storage::background(ctx, move || storage::list(&scope, target));
        self.failed = self.pending.is_none();
        if self.failed {
            self.reload_after_load = false;
        }
    }

    /// Queue one acknowledged save for the writer. Eligibility is
    /// decided by the caller at acknowledgement time; the queued write
    /// completes under that decision even if the item stops qualifying
    /// in the meantime. Later revocation still blocks viewing and
    /// restoring (the window rechecks `history_allowed`), it does not
    /// recall a sealed copy already written on this disk.
    pub fn record(
        &mut self,
        capture: Capture<'_>,
        e: &Editor,
        pending: &super::PendingSave,
        result: &ScriptSaved,
        seed_epoch: Option<u64>,
    ) {
        let opened = seed_epoch.map(|_| Revision::new(Uuid::new_v4(), e.baseline.clone(), e.baseline_compile, Outcome::Opened));
        let outcome = if !result.compiled {
            Outcome::CompileFailed
        } else if result.checked {
            Outcome::Compiled
        } else {
            Outcome::Saved
        };
        let saved = Revision::new(pending.request, pending.source.clone(), pending.compile, outcome);
        let target = e.target;
        self.write(capture.ctx, capture.scope, Some(target), move |scope| {
            storage::append(scope, target, opened, seed_epoch, saved, capture.limit.min(MAX_HISTORY_REVISIONS))
        });
    }

    fn write(
        &mut self,
        ctx: &Context,
        scope: Scope,
        target: Option<ScriptTarget>,
        task: impl FnOnce(&Scope) -> io::Result<()> + Send + 'static,
    ) {
        let destination = scope.clone();
        let work = storage::write_background(ctx, move || task(&destination));
        self.writes.push((scope, target, work));
    }

    /// Whether a clear is queued or running: at exit it outranks ordinary
    /// appends, because the user explicitly asked for those revisions to
    /// be gone (see `finish_writes`).
    pub(super) fn has_pending_clear(&self) -> bool {
        self.marker_pending.is_some() || self.writes.iter().any(|(_, target, _)| target.is_none())
    }

    /// Whether the clear-failed notice belongs to the scope on show.
    pub(super) fn clear_failed_visible(&self) -> bool {
        self.clear_failed_scope.is_some() && self.clear_failed_scope.as_ref() == self.scope.as_ref()
    }

    /// The exit drain: wait for the writer queue, then collect every
    /// queued write's outcome — shutdown runs no later `poll`, so a
    /// failure here would otherwise pass unnoticed. True only when the
    /// queue drained and nothing failed.
    pub(super) fn finish_writes(&mut self, ctx: &Context, limit: Duration) -> bool {
        let started = Instant::now();
        // Collect the marker first: its thread is independent of the
        // writer lane, and collecting it now lets a waiting clear join
        // the lane in time for the drain below. A publication failure
        // queues the clear anyway (its worker-side note is then the
        // last chance to publish); a timeout puts the marker back for
        // one more check after the drain. Every wait shares the one
        // overall `limit`.
        let mut queued_clear: Option<(Scope, String)> = None;
        if let Some((scope, token, rx)) = self.marker_pending.take() {
            match rx.recv_timeout(limit.saturating_sub(started.elapsed())) {
                Ok(Ok(())) => {
                    if std::mem::take(&mut self.clear_after_marker) {
                        queued_clear = Some((scope, token));
                    }
                }
                Ok(Err(_)) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    log::warn!("script history: could not publish the clear marker at exit");
                    self.clear_failed_scope = Some(scope.clone());
                    if std::mem::take(&mut self.clear_after_marker) {
                        queued_clear = Some((scope, token));
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    log::warn!("script history: clear marker still publishing at exit");
                    self.marker_pending = Some((scope, token, rx));
                }
            }
        }
        if let Some((scope, token)) = queued_clear {
            self.write(ctx, scope, None, move |s| storage::clear_grid(s, &token));
        }
        let mut drained = storage::flush(limit.saturating_sub(started.elapsed()));
        if let Some((scope, token, rx)) = self.marker_pending.take() {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    if std::mem::take(&mut self.clear_after_marker) {
                        self.write(ctx, scope, None, move |s| storage::clear_grid(s, &token));
                        drained = storage::flush(limit.saturating_sub(started.elapsed())) && drained;
                    }
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    log::warn!("script history: could not publish the clear marker at exit");
                    self.clear_failed_scope = Some(scope.clone());
                    if std::mem::take(&mut self.clear_after_marker) {
                        self.write(ctx, scope, None, move |s| storage::clear_grid(s, &token));
                        drained = storage::flush(limit.saturating_sub(started.elapsed())) && drained;
                    }
                }
                _ => {
                    log::warn!("script history: clear marker still publishing at exit");
                    self.marker_pending = Some((scope, token, rx));
                }
            }
        }
        let mut failed = 0;
        self.writes.retain(|(_, _, rx)| match rx.try_recv() {
            Ok(Ok(())) => false,
            Ok(Err(_)) => {
                failed += 1;
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(_) => {
                failed += 1;
                false
            }
        });
        // An unfinished clear needs no marker from here: the marker
        // thread published it ahead of the clear, and `clear_grid`
        // re-notes it if it fails — publication never rides this
        // shutdown thread's I/O.
        if failed > 0 {
            log::warn!("script history: {failed} queued write(s) failed at exit");
        }
        drained && failed == 0
    }

    /// A published clear-intent marker releases the clear queued behind
    /// it; a failed publication records the failure and queues the clear
    /// anyway (as `finish_writes` does at exit).
    fn poll_marker(&mut self, ctx: &Context) {
        let outcome = self.marker_pending.as_ref().map(|(_, _, rx)| rx.try_recv());
        // The intermediate publication failure is logged separately: the
        // user-facing notice waits for the queued clear's outcome below.
        match &outcome {
            Some(Ok(Err(error))) => {
                log::warn!("script history: could not publish the clear marker: {error}");
            }
            Some(Err(TryRecvError::Disconnected)) => {
                log::warn!("script history: clear marker publisher disconnected");
            }
            _ => {}
        }
        match outcome {
            Some(Ok(Ok(()))) => {
                let (scope, token, _) = self.marker_pending.take().expect("marker pending was checked");
                if std::mem::take(&mut self.clear_after_marker) {
                    self.write(ctx, scope, None, move |s| storage::clear_grid(s, &token));
                }
            }
            Some(Ok(Err(_))) | Some(Err(TryRecvError::Disconnected)) => {
                let (scope, token, _) = self.marker_pending.take().expect("marker pending was checked");
                // Keep the per-scope failure for when Revisions next
                // opens, but defer the user-facing write-failed notice:
                // the clear queued below usually succeeds, and its
                // outcome is what poll() surfaces (success retires the
                // scope failure; failure sets both there).
                self.clear_failed_scope = Some(scope.clone());
                // Queue the confirmed clear anyway: `clear_grid`
                // re-notes the marker on the writer thread if it fails,
                // and a successful clear needs no marker. Dropping it
                // here would leave the revisions in place with nothing
                // owed on the next launch.
                if std::mem::take(&mut self.clear_after_marker) {
                    self.write(ctx, scope, None, move |s| storage::clear_grid(s, &token));
                }
            }
            _ => {}
        }
    }

    fn poll(&mut self, ctx: &Context) {
        self.poll_marker(ctx);
        let mut refresh = false;
        self.writes.retain(|(scope, target, rx)| {
            let relevant = Some(scope) == self.scope.as_ref();
            match rx.try_recv() {
                Ok(Ok(())) => {
                    // Retire the failure notice for this scope even when
                    // another scope is on show now: the scope equality
                    // check is what scopes the retirement.
                    if target.is_none() && self.clear_failed_scope.as_ref() == Some(scope) {
                        self.clear_failed_scope = None;
                    }
                    refresh |= relevant && (target.is_none() || *target == self.target);
                    false
                }
                Err(TryRecvError::Empty) => true,
                _ => {
                    // No readable vault key (Linux without a Secret
                    // Service answering): every save fails the same way,
                    // so say so once per session with the reason (the
                    // pending notice the app shows) instead of the
                    // generic warning at every save.
                    if relevant && !self.key_notice_shown && !storage::key_readable(scope) {
                        self.key_notice_shown = true;
                        self.key_unavailable = true;
                    } else {
                        self.write_failed |= relevant;
                    }
                    if relevant && target.is_none() {
                        // A failed clear may have removed only some records:
                        // reload what is actually stored and say so.
                        self.clear_failed_scope = Some(scope.clone());
                        refresh = true;
                    }
                    false
                }
            }
        });
        if refresh && self.open {
            self.refresh(ctx);
        }
        if let Some(rx) = self.pending.as_ref() {
            match rx.try_recv() {
                Ok(Ok(list)) => {
                    let selected = self.selection().map(|old| old.id);
                    self.selected = list
                        .revisions
                        .iter()
                        .position(|revision| Some(revision.id) == selected)
                        .unwrap_or_default();
                    self.list = Some(list);
                    self.pending = None;
                    self.failed = false;
                    if std::mem::take(&mut self.reload_after_load) {
                        self.refresh(ctx);
                    }
                }
                Err(TryRecvError::Empty) => {}
                _ => {
                    self.pending = None;
                    self.list = None;
                    self.preview = Preview::default();
                    self.failed = true;
                    if std::mem::take(&mut self.reload_after_load) {
                        self.refresh(ctx);
                    }
                }
            }
        }
        self.poll_generation(ctx);
    }

    /// Another viewer's save or clear moves the stored generation on; when
    /// it differs from the loaded list's, reload the list.
    fn poll_generation(&mut self, ctx: &Context) {
        if self.open
            && self.list.is_some()
            && self.generation_pending.is_none()
            && self
                .last_generation_check
                .is_none_or(|checked| checked.elapsed() >= Duration::from_secs(1))
            && let Some(scope) = self.scope.clone()
        {
            self.last_generation_check = Some(Instant::now());
            self.generation_pending = storage::background(ctx, move || storage::generation(&scope));
        }
        if let Some(rx) = self.generation_pending.as_ref() {
            match rx.try_recv() {
                Ok(Ok(generation)) => {
                    self.generation_pending = None;
                    if self.open && self.list.as_ref().is_some_and(|list| list.generation != generation) {
                        self.refresh(ctx);
                    }
                }
                Ok(Err(_)) => self.generation_pending = None,
                Err(TryRecvError::Empty) => {}
                Err(_) => self.generation_pending = None,
            }
        }
    }

    /// Take the pending once-per-session no-wallet notice, if a write
    /// failed because the vault key is unavailable.
    pub(super) fn take_key_notice(&mut self) -> bool {
        std::mem::take(&mut self.key_unavailable)
    }

    fn selection(&self) -> Option<&Revision> {
        self.list.as_ref()?.revisions.get(self.selected)
    }

    pub fn show(&mut self, ctx: &Context, p: &Palette, documents: &mut [Editor], settings: &ScriptSettings, demo_capture: bool) -> bool {
        self.poll(ctx);
        if self.open {
            if let Some(e) = documents
                .iter_mut()
                .find(|e| Some(e.target) == self.target && e.history_allowed && e.loaded && !e.closed)
            {
                self.window(ctx, p, e, settings, settings.local_history || demo_capture);
            } else {
                self.close();
            }
        }
        self.clear_dialog(ctx, p);
        std::mem::take(&mut self.write_failed)
    }

    fn window(&mut self, ctx: &Context, p: &Palette, e: &mut Editor, settings: &ScriptSettings, capture_enabled: bool) {
        let mut open = self.open;
        let mut floater = Floater::new(
            WINDOW,
            tr!("script-history-title-named", script = e.name.as_str()),
            ctx.content_rect().center() - WINDOW_SIZE / 2.0,
            WINDOW_SIZE,
        );
        floater.min_size = Vec2::new(510.0, 320.0);
        let mut refresh = false;
        let mut clear = false;
        floater.actions.push(("refresh", tr!("script-history-refresh"), &mut refresh));
        floater.actions.push(("trash-filled", tr!("script-history-clear"), &mut clear));
        let command = floater
            .show(ctx, p, &mut open, |ui| self.body(ui, p, e, settings, capture_enabled))
            .flatten();
        if !open {
            self.close();
            return;
        }
        if refresh {
            self.refresh(ctx);
        }
        if clear {
            self.request_clear();
        }
        match command {
            Some(Confirmation::Restore) if !e.dirty() => self.restore(ctx, e),
            Some(Confirmation::Restore) => self.restore_confirmation = self.selection().map(|revision| revision.id),
            None => {}
        }
        if let Some(selected) = self.restore_confirmation {
            if self.selection().is_none_or(|revision| selected != revision.id) {
                self.restore_confirmation = None;
                return;
            }
            let dialog = Modal::new(Id::unique("script_history_restore")).show(ctx, |ui| {
                ui.label(tr!("script-history-replace-confirm"));
                ui.horizontal(|ui| {
                    let accept = widgets::action_button_if(
                        ui,
                        p,
                        "restore",
                        tr!("script-history-use"),
                        widgets::ActionKind::Primary,
                        Vec2::new(0.0, 28.0),
                        self.can_restore(e),
                    )
                    .clicked();
                    let cancel = widgets::flat_button(ui, p, tr!("common-cancel")).clicked();
                    (accept, cancel)
                })
                .inner
            });
            if dialog.inner.0 {
                self.restore(ctx, e);
            }
            if dialog.inner.0 || dialog.inner.1 || dialog.should_close() {
                self.restore_confirmation = None;
            }
        }
    }

    fn clear_dialog(&mut self, ctx: &Context, p: &Palette) {
        let Some(scope) = self.scope.clone().filter(|_| self.clear_confirmation) else {
            return;
        };
        let pending_clear = self.has_pending_clear();
        let dialog = Modal::new(Id::unique("script_history_clear")).show(ctx, |ui| {
            ui.label(tr!("script-history-clear-confirm"));
            ui.horizontal(|ui| {
                let accept = widgets::action_button_if(
                    ui,
                    p,
                    "trash-filled",
                    tr!("script-history-clear"),
                    widgets::ActionKind::Danger,
                    Vec2::ZERO,
                    !pending_clear,
                )
                .clicked();
                let cancel = widgets::flat_button(ui, p, tr!("common-cancel")).clicked();
                (accept, cancel)
            })
            .inner
        });
        if dialog.inner.0 && !pending_clear {
            // The list stays until the clear lands (or fails and reloads):
            // poll refreshes it either way. The incomplete marker is
            // published on its own thread first, and the clear is queued
            // only once it lands: even an exit that abandons the clear
            // leaves the next launch showing the clear-failed notice,
            // and a successful clear removes the marker again.
            self.clear_after_marker = true;
            if self.marker_pending.is_none() {
                let token = Uuid::new_v4().to_string();
                let published = storage::spawn_clear_marker(scope.clone(), &token);
                self.marker_pending = Some((scope, token, published));
            }
        }
        if dialog.inner.0 || dialog.inner.1 || dialog.should_close() {
            self.clear_confirmation = false;
        }
    }

    fn can_restore(&self, e: &Editor) -> bool {
        e.history_allowed
            && e.can_edit
            && e.loaded
            && e.loading.is_none()
            && e.saving.is_none()
            && !e.colors.active()
            && self
                .selection()
                .is_some_and(|r| r.source != e.source && ((r.compile == CompileTarget::Luau.name()) == e.lua()))
    }

    fn restore(&mut self, ctx: &Context, e: &mut Editor) {
        if !self.can_restore(e) {
            return;
        }
        let Some(revision) = self.selection().cloned() else { return };
        // Another viewer may have cleared or rewritten the history since
        // this list was loaded: apply only what still matches the stored
        // generation, and refresh rather than restore a vanished revision.
        let listed = self.list.as_ref().map(|list| list.generation);
        let current = self.scope.as_ref().map(storage::generation);
        match (listed, current) {
            (Some(listed), Some(Ok(now))) if listed == now => {}
            (Some(_), Some(Ok(_))) => {
                e.status = tr!("script-history-changed").into();
                self.refresh(ctx);
                return;
            }
            _ => {
                e.status = tr!("script-history-unverified").into();
                self.refresh(ctx);
                return;
            }
        }
        let window = format!("script_editor_{}_{}", e.target.object, e.target.item);
        let id = Id::unique((&window, "source_text"));
        let len = e.source.chars().count();
        editing::replace_text(ctx, id, &mut e.source, 0..len, &revision.source);
        // The whole source is replaced: a snippet session (or popup)
        // tied to the old text must not survive into the restored one.
        view::clear_transient(e);
        e.tools.processed = false;
        self.restored_target = Some(e.target);
        e.raise = true;
        e.status = tr!("script-history-restored").into();
        ctx.memory_mut(|memory| memory.request_focus(id));
        self.close();
    }

    fn body(&mut self, ui: &mut Ui, p: &Palette, e: &Editor, settings: &ScriptSettings, enabled: bool) -> Option<Confirmation> {
        let busy = self
            .writes
            .iter()
            .any(|(scope, target, _)| Some(scope) == self.scope.as_ref() && target.is_none());
        let mut command = None;
        if !enabled {
            ui.label(RichText::new(tr!("script-history-disabled")).color(p.muted));
        }
        if self.clear_failed_visible() {
            ui.label(RichText::new(tr!("script-history-clear-failed")).color(p.warn));
        }
        let has_revisions = self.list.as_ref().is_some_and(|list| !list.revisions.is_empty());
        if has_revisions && self.list.as_ref().is_some_and(|list| list.unreadable) {
            ui.label(RichText::new(tr!("script-history-unreadable")).color(p.warn));
        }
        ui.add_space(6.0);

        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        if !has_revisions {
            let (label, color) = if self.failed || self.list.as_ref().is_some_and(|list| list.unreadable) {
                (tr!("script-history-unreadable"), p.warn)
            } else if self.pending.is_some() || busy {
                (tr!("common-loading-2"), p.muted)
            } else {
                (tr!("script-history-empty"), p.muted)
            };
            let mut empty = pane(ui, p, "history_empty", area, p.bar);
            empty.with_layout(Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
                ui.label(RichText::new(label).color(color));
            });
            return command;
        }

        // Keep the action outside both scrolling panes.
        let footer_height = 30.0;
        let footer = area.with_min_y(area.bottom() - footer_height);
        let panes = area.with_max_y(footer.top() - 8.0);
        let sidebar_width = (panes.width() * 0.30).clamp(145.0, 216.0);
        let sidebar = panes.with_max_x(panes.left() + sidebar_width);
        let detail = panes.with_min_x(sidebar.right() + 8.0);
        self.revision_list(&mut pane(ui, p, "history_list", sidebar, p.bar), p);
        self.revision_preview(&mut pane(ui, p, "history_preview", detail, p.bar), p, settings);
        let restore = !busy && self.can_restore(e);
        let mut footer = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("history_footer")
                .max_rect(footer)
                .layout(Layout::left_to_right(Align::Center)),
        );
        if restore {
            footer.label(RichText::new(tr!("script-history-restore-hint")).small().color(p.muted));
        }
        footer.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::action_button_if(
                ui,
                p,
                "restore",
                tr!("script-history-use"),
                widgets::ActionKind::Primary,
                Vec2::new(0.0, footer_height),
                restore,
            )
            .clicked()
            {
                command = Some(Confirmation::Restore);
            }
        });
        command
    }

    fn revision_list(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(list) = self.list.as_ref() else { return };
        ui.label(RichText::new(tr!("script-history-revisions")).strong().color(p.ink));
        ui.add_space(4.0);
        let scale = fonts::scale(ui.ctx()).max(1.0);
        let height = ui.available_height();
        let year = chrono::Local::now().year();
        let note_height = 16.0 * scale;
        ScrollArea::vertical()
            .id_salt("history_revisions")
            .max_height((height - note_height - 6.0).max(0.0))
            .auto_shrink([false, false])
            .show_rows(ui, 42.0 * scale, list.revisions.len(), |ui, range| {
                for index in range {
                    if revision_row(ui, p, &list.revisions[index], year, self.selected == index, 42.0 * scale).clicked() {
                        self.selected = index;
                    }
                }
            });
        ui.add_space(6.0);
        let note = ui.available_rect_before_wrap();
        ui.scope_builder(egui::UiBuilder::new().max_rect(note).layout(Layout::bottom_up(Align::Min)), |ui| {
            ui.label(RichText::new(tr!("script-history-stored-locally")).small().color(p.muted));
        });
    }

    fn revision_preview(&mut self, ui: &mut Ui, p: &Palette, settings: &ScriptSettings) {
        let Some(list) = self.list.as_ref() else { return };
        let Some(revision) = list.revisions.get(self.selected) else {
            return;
        };
        let previous = list.revisions.get(self.selected + 1);
        let mut tab = usize::from(self.source_view);
        let tabs = [(tr!("script-history-changes"), true), (tr!("script-tab-source"), true)];
        widgets::segmented(ui, p, &mut tab, &tabs);
        self.source_view = tab == 1;
        ui.add_space(3.0);
        let rect = ui.available_rect_before_wrap();
        let background = settings.color(ColorRole::Background, p);
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, background);
        let inner = rect - egui::Margin::same(4);
        let mut code = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("history_code_panel")
                .max_rect(inner)
                .layout(Layout::top_down(Align::Min)),
        );
        code.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.preview.show(&mut code, p, revision, previous, settings, self.source_view);
    }
}

fn pane(ui: &mut Ui, p: &Palette, salt: &str, rect: Rect, fill: egui::Color32) -> Ui {
    ui.painter().rect(
        rect,
        ui.visuals().window_corner_radius,
        fill,
        widgets::border_stroke(p, egui::Stroke::NONE),
        egui::StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect.shrink(9.0))
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

fn revision_row(ui: &mut Ui, p: &Palette, revision: &Revision, year: i32, selected: bool, height: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let (status, mark) = match revision.outcome {
        Outcome::Opened => (tr!("script-history-opened"), p.muted),
        Outcome::Compiled => (tr!("script-history-compiled"), p.success),
        Outcome::CompileFailed => (tr!("script-history-compile-failed"), p.warn),
        Outcome::Saved => (tr!("script-history-not-compiled"), p.muted),
    };
    let radius = ui.visuals().window_corner_radius;
    if selected {
        // Outlined, not filled: the solid violet stays with the primary
        // action, and the status dot keeps its colour on this row.
        ui.painter().rect(
            rect,
            radius,
            p.raised,
            widgets::border_stroke(p, egui::Stroke::new(1.0, p.violet)),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, radius, p.raised);
    }
    let (ink, detail) = (p.ink, p.muted);
    let inner = rect.shrink2(Vec2::new(9.0, 0.0));
    let date = chrono::DateTime::from_timestamp_millis(revision.time)
        .map(|utc| {
            let local = utc.with_timezone(&chrono::Local);
            let previous_year = (local.year() != year).then_some(i64::from(local.year()));
            let day = crate::ui::land::day_month(previous_year, local.month() as usize, i64::from(local.day()));
            format!("{day} · {}", local.format("%H:%M:%S"))
        })
        .unwrap_or_default();
    let y = inner.center().y;
    let title = FontId::new(13.5, fonts::semibold(ui.ctx()));
    let status_font = FontId::proportional(11.5);
    let half_gap = widgets::two_lines_gap(ui, &title, &status_font, 17.0) / 2.0;
    let text_x = inner.left() + 12.0;
    let text_width = (inner.right() - text_x).max(0.0);
    ui.painter().circle_filled(egui::pos2(inner.left() + 3.0, y + half_gap), 3.0, mark);
    widgets::paint_elided(ui, &date, egui::pos2(text_x, y - half_gap), text_width, title, ink);
    widgets::paint_elided(ui, status, egui::pos2(text_x, y + half_gap), text_width, status_font, detail);
    let description = format!("{date}\n{status}");
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &description));
    response.on_hover_text(description).on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
enum Kind {
    Same,
    Removed,
    Added,
}

type Highlights = Vec<(Range<usize>, ColorRole)>;

struct CodeRow {
    kind: Kind,
    before: Option<usize>,
    after: Option<usize>,
    text: String,
    highlights: Highlights,
}

/// Follow the original tokens across line boundaries so a comment or string
/// keeps the editor's syntax color even where one of its lines has changed.
struct Lines {
    tokens: std::iter::Peekable<std::vec::IntoIter<(Range<usize>, ColorRole)>>,
    offset: usize,
    number: usize,
}

impl Lines {
    fn new(source: &str, lua: bool) -> Self {
        let tokens = if lua {
            syntax::highlight_lua(source)
        } else {
            syntax::highlight(source)
        };
        Self {
            tokens: tokens.into_iter().peekable(),
            offset: 0,
            number: 1,
        }
    }

    fn take(&mut self, len: usize, color: bool) -> (usize, Highlights) {
        let start = self.offset;
        let end = start + len;
        let number = self.number;
        self.offset = end + 1;
        self.number += 1;
        let mut spans = Vec::new();
        if color {
            while let Some((range, role)) = self.tokens.peek() {
                if range.start >= end {
                    break;
                }
                let first = range.start.max(start);
                let last = range.end.min(end);
                if first < last {
                    spans.push((first - start..last - start, *role));
                }
                if range.end > end {
                    break;
                }
                self.tokens.next();
            }
        }
        (number, spans)
    }
}

fn code_rows(archived: &str, current: Option<&str>, old_lua: bool, new_lua: bool) -> Option<Vec<CodeRow>> {
    let rows = match current {
        Some(current) => diff(archived, current)?,
        None => archived.split('\n').map(|line| (Kind::Same, line.to_owned())).collect(),
    };
    let mut before = Lines::new(archived, old_lua);
    let mut after = current.map(|text| Lines::new(text, new_lua));
    Some(
        rows.into_iter()
            .map(|(kind, text)| {
                let len = text.len();
                let (before, after, highlights) = match kind {
                    Kind::Same => {
                        let (old, highlights) = before.take(len, true);
                        let new = after.as_mut().map(|lines| lines.take(len, false).0);
                        (Some(old), new, highlights)
                    }
                    Kind::Removed => {
                        let (old, highlights) = before.take(len, true);
                        (Some(old), None, highlights)
                    }
                    Kind::Added => {
                        let (new, highlights) = after.as_mut().expect("diff has a current source").take(len, true);
                        (None, Some(new), highlights)
                    }
                };
                CodeRow {
                    kind,
                    before,
                    after,
                    text,
                    highlights,
                }
            })
            .collect(),
    )
}

#[derive(Default)]
struct Preview {
    stamp: Option<(Uuid, Option<Uuid>, bool, u64)>,
    rows: Option<Vec<CodeRow>>,
    pending: Option<Receiver<io::Result<Option<Vec<CodeRow>>>>>,
    widest_number: usize,
    content_font: f32,
    /// The widest text laid out for this preview, only ever growing: the
    /// horizontal scroll width is fixed from it, so scrolling the long
    /// line out of view cannot shrink the content and reset the offset.
    content_width: f32,
}

impl Preview {
    fn show(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        revision: &Revision,
        previous: Option<&Revision>,
        settings: &ScriptSettings,
        source: bool,
    ) {
        if let Some(rx) = self.pending.as_ref() {
            match rx.try_recv() {
                Ok(Ok(rows)) => {
                    self.widest_number = rows
                        .as_ref()
                        .and_then(|rows| rows.iter().filter_map(|row| row.before.max(row.after)).max())
                        .unwrap_or(1);
                    self.content_width = 0.0;
                    self.rows = rows;
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
                _ => {
                    self.rows = None;
                    self.pending = None;
                }
            }
        }
        // Changes compares the revision with the one before it (the change
        // that produced it); the oldest revision has none, so all of it is
        // added.
        let stamp = (
            revision.id,
            previous.map(|previous| previous.id),
            source,
            crate::lsl_keywords::generation(),
        );
        if self.stamp != Some(stamp) && self.pending.is_none() {
            self.stamp = Some(stamp);
            let selected = revision.source.clone();
            let selected_lua = revision.compile == CompileTarget::Luau.name();
            let (archived, old_lua) = match previous {
                Some(previous) => (previous.source.clone(), previous.compile == CompileTarget::Luau.name()),
                None => (String::new(), selected_lua),
            };
            self.rows = None;
            self.content_width = 0.0;
            self.pending = storage::background(ui.ctx(), move || {
                if source {
                    Ok(code_rows(&selected, None, selected_lua, selected_lua))
                } else {
                    Ok(code_rows(&archived, Some(&selected), old_lua, selected_lua))
                }
            });
            if self.pending.is_none() {
                self.stamp = None;
                ui.label(tr!("script-history-unreadable"));
                return;
            }
        }
        if self.pending.is_some() {
            ui.label(tr!("common-loading-2"));
            return;
        }
        let Some(code) = self.rows.as_ref() else {
            ui.label(tr!("script-history-diff-too-large"));
            return;
        };
        let font_size = settings.font_size.clamp(8.0, 32.0);
        let font = FontId::monospace(font_size);
        if self.content_font != font_size {
            // Widths measured at another size no longer fix the scroll width.
            self.content_font = font_size;
            self.content_width = 0.0;
        }
        let line_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
        let gutter = Gutter::new(ui, &font, p.muted, self.widest_number.max(1), source);
        ui.visuals_mut().selection.bg_fill = settings.color(ColorRole::Selection, p);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // Snap the viewport to whole rows so a line is never sheared by the
        // panel's bottom edge.
        let rows_height = (ui.available_height() / line_height).floor().max(1.0) * line_height;
        let mut widest_text = self.content_width;
        ScrollArea::both()
            .id_salt(("history_code", revision.id, source))
            .max_height(rows_height)
            .min_scrolled_width(gutter.width + 8.0 + widest_text)
            .auto_shrink([false, false])
            .show_rows(ui, line_height, code.len(), |ui, rows| {
                // The viewport child does not inherit this Ui's spacing:
                // without this the rows stack with the default vertical
                // item spacing on top of their slot height.
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let clip = ui.clip_rect();
                let divider = clip.left() + gutter.width;
                let visible = rows.end - rows.start;
                for row in &code[rows] {
                    widest_text = widest_text.max(row.show(ui, p, settings, &font, line_height, &gutter, source));
                }
                let bottom = (clip.top() + visible as f32 * line_height).min(clip.bottom());
                // Same stroke as the script editor's own gutter line
                // (ui/scripts/view.rs), deliberately not the shared
                // divider role, so the two gutters match.
                ui.painter()
                    .vline(divider, egui::Rangef::new(clip.top(), bottom), egui::Stroke::new(1.0, p.muted_dim));
            });
        self.content_width = widest_text;
    }
}

impl CodeRow {
    #[allow(clippy::too_many_arguments)]
    fn show(
        &self,
        ui: &mut Ui,
        p: &Palette,
        settings: &ScriptSettings,
        font: &FontId,
        height: f32,
        gutter_width: &Gutter,
        source: bool,
    ) -> f32 {
        let clip = ui.clip_rect();
        let gutter = clip.left();
        let marker = match self.kind {
            Kind::Same => None,
            Kind::Removed => Some(("−", p.danger)),
            Kind::Added => Some(("+", p.success)),
        };
        let job = egui::text::LayoutJob {
            text: self.text.clone(),
            sections: self
                .highlights
                .iter()
                .map(|(range, role)| egui::text::LayoutSection {
                    leading_space: 0.0,
                    byte_range: range.start.into()..range.end.into(),
                    format: egui::TextFormat::simple(font.clone(), settings.color(*role, p)),
                })
                .collect(),
            ..Default::default()
        };
        let galley = ui.painter().layout_job(job);
        let text_width = galley.size().x;
        // Allocate the exact slot and paint by hand: a horizontal layout
        // here reports a taller row than its contents, which would space
        // the lines wider than the editor's.
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::hover());
        if let Some((_, color)) = marker {
            let highlight = Rect::from_min_max(
                egui::pos2(gutter + gutter_width.width, rect.top()),
                egui::pos2(clip.right(), rect.bottom()),
            );
            let tint = settings.color(ColorRole::Background, p).lerp_to_gamma(color, 0.15);
            ui.painter().rect_filled(highlight, 0.0, tint);
        }
        let text_top = rect.top() + (height - galley.size().y) / 2.0;
        let clipped = ui.clip_rect();
        ui.set_clip_rect(clipped.with_min_x(gutter + gutter_width.width));
        // The text starts at the row's own (scrolling) left edge; the
        // gutter numbers stay anchored to the clip's left edge.
        ui.painter().galley(
            egui::pos2(rect.left() + gutter_width.width + 8.0, text_top),
            galley,
            egui::Color32::TRANSPARENT,
        );
        ui.set_clip_rect(clipped);
        let center = rect.center().y;
        let number = |x, value: Option<usize>, ink: egui::Color32| {
            if let Some(n) = value {
                ui.painter()
                    .text(egui::pos2(gutter + x, center), egui::Align2::RIGHT_CENTER, n, font.clone(), ink);
            }
        };
        if source {
            number(gutter_width.before, self.before, p.muted);
        } else {
            // The revision's own numbers recede; the current editor's lead.
            number(gutter_width.before, self.before, p.muted_dim);
            number(gutter_width.after, self.after, p.muted);
            if let Some((sign, ink)) = marker {
                ui.painter().text(
                    egui::pos2(gutter + gutter_width.marker, center),
                    egui::Align2::CENTER_CENTER,
                    sign,
                    font.clone(),
                    ink,
                );
            }
        }
        text_width
    }
}

// Trim unchanged edges before looking for common lines. Bound the work for
// large rewrites so the frame stays responsive; the Source tab can still open them.
fn diff(old: &str, current: &str) -> Option<Vec<(Kind, String)>> {
    // No previous revision: everything in the current text is added.
    let old: Vec<_> = if old.is_empty() { Vec::new() } else { old.split('\n').collect() };
    let current: Vec<_> = current.split('\n').collect();
    let prefix = old.iter().zip(&current).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(current[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let lhs = &old[prefix..old.len() - suffix];
    let rhs = &current[prefix..current.len() - suffix];
    let width = rhs.len() + 1;
    let cells = (lhs.len() + 1).checked_mul(width)?;
    if cells > 250_000 {
        return None;
    }
    let mut lengths = vec![0_u32; cells];
    for i in (0..lhs.len()).rev() {
        for j in (0..rhs.len()).rev() {
            let at = i * width + j;
            lengths[at] = if lhs[i] == rhs[j] {
                lengths[at + width + 1] + 1
            } else {
                lengths[at + width].max(lengths[at + 1])
            };
        }
    }
    let mut rows: Vec<_> = old[..prefix].iter().map(|s| (Kind::Same, (*s).to_owned())).collect();
    let (mut i, mut j) = (0, 0);
    while i < lhs.len() || j < rhs.len() {
        if i < lhs.len() && j < rhs.len() && lhs[i] == rhs[j] {
            rows.push((Kind::Same, lhs[i].to_owned()));
            i += 1;
            j += 1;
        } else if i < lhs.len() && (j == rhs.len() || lengths[(i + 1) * width + j] >= lengths[i * width + j + 1]) {
            rows.push((Kind::Removed, lhs[i].to_owned()));
            i += 1;
        } else {
            rows.push((Kind::Added, rhs[j].to_owned()));
            j += 1;
        }
    }
    rows.extend(old[old.len() - suffix..].iter().map(|s| (Kind::Same, (*s).to_owned())));
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_keeps_line_numbers_and_multiline_colors_across_a_change() {
        let rows = code_rows(
            "/* comment\nold */\nstate_entry()",
            Some("/* comment\nnew */\nstate_entry()"),
            false,
            false,
        )
        .unwrap();
        assert_eq!(
            rows.iter().map(|row| (row.before, row.after)).collect::<Vec<_>>(),
            [(Some(1), Some(1)), (Some(2), None), (None, Some(2)), (Some(3), Some(3)),]
        );
        for changed in &rows[1..=2] {
            assert_eq!(changed.highlights, [(0..changed.text.len(), ColorRole::Comment)]);
        }
    }

    #[test]
    fn confirmed_save_keeps_submitted_text_and_restore_is_undoable() {
        use super::super::{Action, Editors};

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(scope.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        editors.documents[0].source = "submitted".into();
        let Some(Action::Save { request, .. }) = editors.documents[0].save() else {
            panic!("no save queued")
        };
        editors.documents[0].source = "typed while saving".into();
        let reply = ScriptSaved {
            asset: Uuid::new_v4(),
            compiled: false,
            checked: true,
            errors: Vec::new(),
        };
        assert!(editors.saved_with_history(request, target, &Ok(reply), Some((&ctx, scope.clone(), 50))));
        storage::flush(std::time::Duration::from_secs(2));
        let list = storage::list(&scope, target).unwrap();
        assert_eq!(list.revisions[0].source, "submitted");
        assert_eq!(list.revisions[0].outcome, Outcome::CompileFailed);
        assert_eq!(list.revisions[1].source, "opened");
        let e = &mut editors.documents[0];
        assert_eq!(e.source, "typed while saving");
        let mut history = History {
            list: Some(list),
            ..History::default()
        };
        history.scope = Some(scope.clone());
        assert!(!history.can_restore(e));
        e.history_allowed = true;
        history.restore(&ctx, e);
        assert_eq!(e.source, "submitted");
        let window = format!("script_editor_{}_{}", target.object, target.item);
        editing::undo(&ctx, Id::unique((&window, "source_text")), &mut e.source, false);
        assert_eq!(e.source, "typed while saving");
        storage::clear_grid(&scope, "test").unwrap();
    }

    fn save_and_ack(editors: &mut super::super::Editors, ctx: &Context, scope: &Scope, target: ScriptTarget, text: &str) {
        use super::super::Action;

        editors.documents[0].source = text.into();
        let Some(Action::Save { request, .. }) = editors.documents[0].save() else {
            panic!("no save queued");
        };
        let reply = ScriptSaved {
            asset: Uuid::new_v4(),
            compiled: true,
            checked: true,
            errors: Vec::new(),
        };
        assert!(editors.saved_with_history(request, target, &Ok(reply), Some((ctx, scope.clone(), 50))));
    }

    fn recorded_sources(scope: &Scope, target: ScriptTarget) -> Vec<String> {
        storage::list(scope, target)
            .unwrap()
            .revisions
            .iter()
            .map(|revision| revision.source.clone())
            .collect()
    }

    #[test]
    fn retained_editor_records_again_after_reconnect_in_the_same_scope() {
        use super::super::Editors;

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(scope.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        editors.documents[0].source = "edited".into();
        editors.disconnected();
        // The same account and grid again: the retained editor is raised
        // without reloading, and its baseline still belongs to this scope.
        editors.set_history_scope(Some(scope.clone()));
        assert!(editors.open(target, "Test".into(), true, true, 0).is_none());
        let e = &mut editors.documents[0];
        e.can_edit = true;
        e.history_allowed = e.history_baseline_is(&scope);
        assert!(e.history_allowed);
        save_and_ack(&mut editors, &ctx, &scope, target, "edited");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target), ["edited", "opened"]);
        save_and_ack(&mut editors, &ctx, &scope, target, "edited again");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target), ["edited again", "edited", "opened"]);
        storage::clear_grid(&scope, "test").unwrap();
    }

    #[test]
    fn retained_editor_saved_to_another_scope_keeps_no_old_baseline() {
        use super::super::Editors;

        let ctx = Context::default();
        let agent = Uuid::new_v4();
        let before = Scope::new(agent, "demo".into(), true);
        let after = Scope::new(agent, "other-grid".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(before.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        editors.documents[0].source = "edited".into();
        editors.disconnected();
        // Another scope: the save is archived there, but the baseline from
        // the first scope does not seed it.
        editors.set_history_scope(Some(after.clone()));
        let e = &mut editors.documents[0];
        e.can_edit = true;
        e.history_allowed = e.history_baseline_is(&after);
        assert!(!e.history_allowed);
        save_and_ack(&mut editors, &ctx, &after, target, "edited");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&after, target), ["edited"]);
        assert!(recorded_sources(&before, target).is_empty());
        save_and_ack(&mut editors, &ctx, &after, target, "edited again");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&after, target), ["edited again", "edited"]);
        storage::clear_grid(&after, "test").unwrap();
    }

    #[test]
    fn restore_refuses_a_revision_cleared_elsewhere() {
        use super::super::{Action, Editors};

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(scope.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        editors.documents[0].source = "submitted".into();
        let Some(Action::Save { request, .. }) = editors.documents[0].save() else {
            panic!("no save queued");
        };
        let reply = ScriptSaved {
            asset: Uuid::new_v4(),
            compiled: true,
            checked: true,
            errors: Vec::new(),
        };
        assert!(editors.saved_with_history(request, target, &Ok(reply), Some((&ctx, scope.clone(), 50))));
        storage::flush(std::time::Duration::from_secs(2));
        let list = storage::list(&scope, target).unwrap();
        let e = &mut editors.documents[0];
        e.source = "current edit".into();
        e.history_allowed = true;
        let mut history = History {
            list: Some(list),
            ..History::default()
        };
        history.scope = Some(scope.clone());
        // Another viewer clears the grid's history after this list loaded.
        storage::clear_grid(&scope, "test").unwrap();
        history.restore(&ctx, e);
        assert_eq!(e.source, "current edit");
    }

    #[test]
    fn clear_outcome_is_tracked_from_its_write_result() {
        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let (tx, rx) = crossbeam_channel::bounded(1);
        tx.send(Err(io::Error::other("locked"))).unwrap();
        let mut history = History {
            scope: Some(scope.clone()),
            writes: vec![(scope.clone(), None, rx)],
            ..History::default()
        };
        history.poll(&ctx);
        assert_eq!(history.clear_failed_scope, Some(scope.clone()));
        assert!(history.clear_failed_visible());
        assert!(history.writes.is_empty());

        let (tx, rx) = crossbeam_channel::bounded(1);
        tx.send(Ok(())).unwrap();
        history.writes.push((scope.clone(), None, rx));
        history.poll(&ctx);
        assert_eq!(history.clear_failed_scope, None);
    }

    #[test]
    fn failed_clear_survives_close_and_reopen() {
        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        tx.send(Err(io::Error::other("locked"))).unwrap();
        let mut history = History {
            scope: Some(scope.clone()),
            writes: vec![(scope.clone(), None, rx)],
            ..History::default()
        };
        history.poll(&ctx);
        assert!(history.clear_failed_visible());
        history.close();
        assert!(history.clear_failed_visible(), "closing the window keeps this session's failure");
        history.open(&ctx, target);
        assert!(history.clear_failed_visible(), "reopening the same target still shows it");
        storage::clear_grid(&scope, "test").unwrap();
    }

    #[test]
    fn clear_before_the_first_save_keeps_the_old_baseline_out() {
        use super::super::Editors;

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(scope.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        // Another viewer clears the grid's history after this editor
        // loaded its baseline: the next save is recorded, but the
        // pre-clear baseline does not seed the cleared history.
        storage::clear_grid(&scope, "test").unwrap();
        save_and_ack(&mut editors, &ctx, &scope, target, "submitted");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target), ["submitted"]);
        save_and_ack(&mut editors, &ctx, &scope, target, "submitted again");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target), ["submitted again", "submitted"]);
        storage::clear_grid(&scope, "test").unwrap();
    }

    #[test]
    fn another_scripts_save_does_not_invalidate_this_baseline() {
        use super::super::{Action, Editors};

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target_a = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let target_b = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(scope.clone()));
        let load_a = editors.open(target_a, "A".into(), true, true, 0).unwrap();
        editors.loaded(load_a, target_a, Ok("opened a".into()));
        let load_b = editors.open(target_b, "B".into(), true, true, 0).unwrap();
        editors.loaded(load_b, target_b, Ok("opened b".into()));
        // Saving (and recording) B first bumps the grid generation; A's
        // baseline, loaded before either save, must still seed A's first
        // recorded save with its opened text.
        editors.documents[1].source = "submitted b".into();
        let Some(Action::Save { request, .. }) = editors.documents[1].save() else {
            panic!("no save queued");
        };
        let reply = ScriptSaved {
            asset: Uuid::new_v4(),
            compiled: true,
            checked: true,
            errors: Vec::new(),
        };
        assert!(editors.saved_with_history(request, target_b, &Ok(reply), Some((&ctx, scope.clone(), 50))));
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target_b), ["submitted b", "opened b"]);

        save_and_ack(&mut editors, &ctx, &scope, target_a, "submitted a");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target_a), ["submitted a", "opened a"]);
        storage::clear_grid(&scope, "test").unwrap();
    }

    #[test]
    fn retained_editor_saved_to_another_scope_then_cleared_keeps_no_seed() {
        use super::super::Editors;

        let ctx = Context::default();
        let agent = Uuid::new_v4();
        let before = Scope::new(agent, "demo".into(), true);
        let after = Scope::new(agent, "other-grid".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        // The old scope's clear epoch starts at 1, so a bare epoch number
        // read there would collide with the new scope's epoch after its
        // first clear (also 1) if the two were ever compared directly.
        storage::clear_grid(&before, "test").unwrap();
        let mut editors = Editors::default();
        editors.set_history_scope(Some(before.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        editors.documents[0].source = "edited".into();
        editors.disconnected();
        editors.set_history_scope(Some(after.clone()));
        editors.documents[0].can_edit = true;
        save_and_ack(&mut editors, &ctx, &after, target, "submitted b");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&after, target), ["submitted b"]);
        // Clearing the new scope moves its epoch to the same number the
        // old scope's epoch had; the next save must still not seed.
        storage::clear_grid(&after, "test").unwrap();
        save_and_ack(&mut editors, &ctx, &after, target, "submitted c");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&after, target), ["submitted c"]);
        storage::clear_grid(&after, "test").unwrap();
    }

    #[test]
    fn clear_then_reload_then_save_seeds_the_reloaded_baseline() {
        use super::super::Editors;

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(scope.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        // History is cleared elsewhere after this editor loaded; a Reload
        // then brings in the grid's current text as the new baseline.
        storage::clear_grid(&scope, "test").unwrap();
        let reload = Uuid::new_v4();
        editors.documents[0].loading = Some(reload);
        editors.documents[0].loading_clear_epoch = None;
        editors.documents[0].loaded = false;
        editors.begin_load_clear_epoch(target);
        editors.loaded(reload, target, Ok("reloaded".into()));
        save_and_ack(&mut editors, &ctx, &scope, target, "submitted");
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target), ["submitted", "reloaded"]);
        storage::clear_grid(&scope, "test").unwrap();
    }

    #[test]
    fn prim_save_records_when_eligible_and_nothing_without_a_capture() {
        use super::super::{Action, Editors};

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::new_v4(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
        editors.set_history_scope(Some(scope.clone()));
        let load = editors.open(target, "Test".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("opened".into()));
        editors.documents[0].running = Some(true);
        editors.documents[0].source = "submitted".into();
        let Some(Action::Save { request, .. }) = editors.demo_experience(target, Uuid::new_v4()) else {
            panic!("no save queued");
        };
        let reply = ScriptSaved {
            asset: Uuid::new_v4(),
            compiled: true,
            checked: true,
            errors: Vec::new(),
        };
        assert!(editors.saved_with_history(request, target, &Ok(reply), Some((&ctx, scope.clone(), 50))));
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(recorded_sources(&scope, target), ["submitted", "opened"]);

        // Without a capture (recording off, or permission revoked before
        // the acknowledgement) the save still lands in the editor's
        // baseline, but nothing is recorded.
        editors.documents[0].source = "again".into();
        let Some(Action::Save { request, .. }) = editors.demo_experience(target, Uuid::new_v4()) else {
            panic!("no save queued");
        };
        let reply = ScriptSaved {
            asset: Uuid::new_v4(),
            compiled: true,
            checked: true,
            errors: Vec::new(),
        };
        assert!(editors.saved_with_history(request, target, &Ok(reply), None));
        storage::flush(std::time::Duration::from_secs(2));
        assert_eq!(editors.documents[0].baseline, "again");
        assert_eq!(recorded_sources(&scope, target), ["submitted", "opened"]);
        storage::clear_grid(&scope, "test").unwrap();
    }

    #[test]
    fn line_diff_preserves_unchanged_text_and_the_final_newline() {
        let rows = diff("first\nold\nlast", "first\nnew\nlast\n").unwrap();
        assert!(matches!(
            rows.as_slice(),
            [(Kind::Same, a), (Kind::Removed, b), (Kind::Added, c), (Kind::Same, d), (Kind::Added, e)]
                if a == "first" && b == "old" && c == "new" && d == "last" && e.is_empty()
        ));
        // No previous revision: the whole text is added, with no phantom
        // removed empty line.
        let added = diff("", "first\nlast").unwrap();
        assert!(matches!(added.as_slice(), [(Kind::Added, a), (Kind::Added, b)] if a == "first" && b == "last"));
    }
}
