//! The Local History window and the hand-off between the script editor and storage.

mod storage;

pub(crate) use storage::{STORE_ENTRY, Scope};

pub(crate) fn flush(limit: std::time::Duration) {
    storage::flush(limit);
}
use storage::{List, Outcome, Revision};

use super::{Editor, editing, settings::MAX_HISTORY_REVISIONS};
use crate::theme::Palette;
use crate::ui::widgets::{self, Floater, Modal};
use aurora_i18n::tr;
use aurora_net::scripts::{CompileTarget, ScriptSaved, ScriptTarget};
use crossbeam_channel::{Receiver, TryRecvError};
use egui::{Context, Id, RichText, Ui, Vec2};
use std::io;
use uuid::Uuid;

const WINDOW: &str = "script_local_history";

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
    writes: Vec<(Scope, Option<ScriptTarget>, Receiver<io::Result<()>>)>,
    list: Option<List>,
    selected: usize,
    source_view: bool,
    failed: bool,
    write_failed: bool,
    restore_confirmation: Option<Uuid>,
    clear_confirmation: bool,
    preview: Preview,
}

#[derive(Clone, Copy)]
enum Confirmation {
    Restore,
    Clear,
}

impl History {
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
        self.list = None;
        self.restore_confirmation = None;
        self.preview = Preview::default();
    }

    pub fn open(&mut self, ctx: &Context, target: ScriptTarget) {
        if self.target != Some(target) {
            self.close();
        }
        self.target = Some(target);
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
        self.pending = storage::background(ctx, move || storage::list(&scope, target));
        self.failed = self.pending.is_none();
    }

    pub fn record(&mut self, capture: Capture<'_>, e: &Editor, pending: &super::PendingSave, result: &ScriptSaved) {
        let opened = Revision::new(Uuid::new_v4(), e.baseline.clone(), e.baseline_compile, Outcome::Opened);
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
            storage::append(scope, target, opened, saved, capture.limit.min(MAX_HISTORY_REVISIONS))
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
        if let Some(work) = storage::background(ctx, move || task(&destination)) {
            self.writes.push((scope, target, work));
        } else {
            self.write_failed = true;
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let mut refresh = false;
        self.writes.retain(|(scope, target, rx)| {
            let relevant = Some(scope) == self.scope.as_ref();
            match rx.try_recv() {
                Ok(Ok(())) => {
                    refresh |= relevant && (target.is_none() || *target == self.target);
                    false
                }
                Err(TryRecvError::Empty) => true,
                _ => {
                    self.write_failed |= relevant;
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
                }
                Err(TryRecvError::Empty) => {}
                _ => {
                    self.pending = None;
                    self.list = None;
                    self.preview = Preview::default();
                    self.failed = true;
                }
            }
        }
    }

    fn selection(&self) -> Option<&Revision> {
        self.list.as_ref()?.revisions.get(self.selected)
    }

    pub fn show(&mut self, ctx: &Context, p: &Palette, documents: &mut [Editor], capture_enabled: bool) -> bool {
        self.poll(ctx);
        if self.open {
            if let Some(e) = documents
                .iter_mut()
                .find(|e| Some(e.target) == self.target && e.history_allowed && e.loaded && !e.closed)
            {
                self.window(ctx, p, e, capture_enabled);
            } else {
                self.close();
            }
        }
        self.clear_dialog(ctx, p);
        std::mem::take(&mut self.write_failed)
    }

    fn window(&mut self, ctx: &Context, p: &Palette, e: &mut Editor, capture_enabled: bool) {
        let mut open = self.open;
        let command = Floater::new(
            WINDOW,
            tr!("script-history-title"),
            ctx.content_rect().center() - Vec2::new(310.0, 205.0),
            Vec2::new(620.0, 410.0),
        )
        .show(ctx, p, &mut open, |ui| self.body(ui, p, e, capture_enabled))
        .flatten();
        if !open {
            self.close();
            return;
        }
        match command {
            Some(Confirmation::Restore) if !e.dirty() => self.restore(ctx, e),
            Some(Confirmation::Restore) => self.restore_confirmation = self.selection().map(|revision| revision.id),
            Some(Confirmation::Clear) => self.request_clear(),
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
                    let accept = ui
                        .add_enabled_ui(self.can_restore(e), |ui| {
                            widgets::flat_button(ui, p, tr!("script-history-use")).clicked()
                        })
                        .inner;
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
        let dialog = Modal::new(Id::unique("script_history_clear")).show(ctx, |ui| {
            ui.label(tr!("script-history-clear-confirm"));
            ui.horizontal(|ui| {
                let accept = widgets::action_button(
                    ui,
                    p,
                    "trash-filled",
                    tr!("script-history-clear"),
                    widgets::ActionKind::Danger,
                    Vec2::ZERO,
                )
                .clicked();
                let cancel = widgets::flat_button(ui, p, tr!("common-cancel")).clicked();
                (accept, cancel)
            })
            .inner
        });
        if dialog.inner.0 {
            self.list = None;
            self.preview = Preview::default();
            self.pending = None;
            self.write(ctx, scope, None, storage::clear_grid);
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
        let Some(revision) = self.selection() else { return };
        let window = format!("script_editor_{}_{}", e.target.object, e.target.item);
        let id = Id::unique((&window, "source_text"));
        let len = e.source.chars().count();
        editing::replace_text(ctx, id, &mut e.source, 0..len, &revision.source);
        e.tools.processed = false;
        e.raise = true;
        e.status = tr!("script-history-restored").into();
        ctx.memory_mut(|memory| memory.request_focus(id));
        self.close();
    }

    fn body(&mut self, ui: &mut Ui, p: &Palette, e: &Editor, enabled: bool) -> Option<Confirmation> {
        ui.strong(&e.name);
        if !enabled {
            ui.label(RichText::new(tr!("script-history-disabled")).color(p.muted));
        }
        if self.failed || self.list.as_ref().is_some_and(|list| list.unreadable) {
            ui.label(RichText::new(tr!("script-history-unreadable")).color(p.warn));
        } else if self.pending.is_some() && self.list.is_none() {
            ui.label(tr!("common-loading-2"));
        }
        let mut command = None;
        ui.horizontal_wrapped(|ui| {
            let busy = self
                .writes
                .iter()
                .any(|(scope, target, _)| Some(scope) == self.scope.as_ref() && target.is_none());
            ui.add_enabled_ui(!busy, |ui| {
                if widgets::flat_button(ui, p, tr!("build-ui-contents-refresh")).clicked() {
                    self.refresh(ui.ctx());
                }
                if widgets::flat_button(ui, p, tr!("script-history-clear")).clicked() {
                    command = Some(Confirmation::Clear);
                }
            });
            if widgets::action_button_if(
                ui,
                p,
                "",
                tr!("script-history-use"),
                widgets::ActionKind::Primary,
                Vec2::new(0.0, 24.0),
                !busy && self.can_restore(e),
            )
            .clicked()
            {
                command = Some(Confirmation::Restore);
            }
        });
        let Some(list) = self.list.as_ref() else { return command };
        if list.revisions.is_empty() {
            if !self.failed {
                ui.label(tr!("script-history-empty"));
            }
            return command;
        }
        let height = ui.available_height().max(110.0);
        let left = 168.0_f32.min(ui.available_width() * 0.42);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(left, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("revision_list")
                    .max_height(height)
                    .show(ui, |ui| {
                        for (index, revision) in list.revisions.iter().enumerate() {
                            let date = chrono::DateTime::from_timestamp_millis(revision.time)
                                .map(|utc| utc.with_timezone(&chrono::Local).format("%x %H:%M:%S").to_string())
                                .unwrap_or_default();
                            let label = match revision.outcome {
                                Outcome::Opened => tr!("script-history-opened"),
                                Outcome::Compiled => tr!("script-history-compiled"),
                                Outcome::CompileFailed => tr!("script-history-compile-failed"),
                                Outcome::Saved => tr!("script-history-not-compiled"),
                            };
                            ui.selectable_value(&mut self.selected, index, format!("{date}\n{label}"));
                        }
                    });
            });
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.source_view, false, tr!("script-history-changes"));
                    ui.selectable_value(&mut self.source_view, true, tr!("script-tab-source"));
                });
                if let Some(revision) = list.revisions.get(self.selected) {
                    self.preview.show(ui, p, revision, &e.source, self.source_view);
                }
            });
        });
        command
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Same,
    Removed,
    Added,
}

type CodeRows = Vec<(Kind, String)>;

#[derive(Default)]
struct Preview {
    stamp: Option<(Uuid, bool)>,
    current: String,
    rows: Option<CodeRows>,
    pending: Option<Receiver<io::Result<Option<CodeRows>>>>,
}

impl Preview {
    fn show(&mut self, ui: &mut Ui, p: &Palette, revision: &Revision, current: &str, source: bool) {
        if let Some(rx) = self.pending.as_ref() {
            match rx.try_recv() {
                Ok(Ok(rows)) => {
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
        let changed = self.stamp != Some((revision.id, source)) || (!source && self.current != current);
        if changed && self.pending.is_none() {
            self.stamp = Some((revision.id, source));
            self.current = if source { String::new() } else { current.to_owned() };
            let comparison = self.current.clone();
            let archived = revision.source.clone();
            self.rows = None;
            self.pending = storage::background(ui.ctx(), move || {
                Ok(if source {
                    Some(archived.split('\n').map(|s| (Kind::Same, s.to_owned())).collect())
                } else {
                    diff(&archived, &comparison)
                })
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
        if !source {
            ui.label(RichText::new(tr!("script-history-comparing")).color(p.muted));
        }
        let line_height = ui.text_style_height(&egui::TextStyle::Monospace);
        let height = ui.available_height().max(80.0);
        egui::ScrollArea::both()
            .id_salt(("history_code", revision.id, source))
            .max_height(height)
            .show_rows(ui, line_height, code.len(), |ui, rows| {
                for (kind, text) in &code[rows] {
                    let (sign, color) = match kind {
                        Kind::Same => (' ', p.ink),
                        Kind::Removed => ('−', p.danger),
                        Kind::Added => ('+', p.success),
                    };
                    ui.label(RichText::new(format!("{sign} {text}")).monospace().color(color));
                }
            });
    }
}

// Trim unchanged edges before looking for common lines. Bound the work for
// large rewrites so the frame stays responsive; the Source tab can still open them.
fn diff(old: &str, current: &str) -> Option<Vec<(Kind, String)>> {
    let old: Vec<_> = old.split('\n').collect();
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
    fn confirmed_save_keeps_submitted_text_and_restore_is_undoable() {
        use super::super::{Action, Editors};

        let ctx = Context::default();
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::new_v4(),
        };
        let mut editors = Editors::default();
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
        assert!(!history.can_restore(e));
        e.history_allowed = true;
        history.restore(&ctx, e);
        assert_eq!(e.source, "submitted");
        let window = format!("script_editor_{}_{}", target.object, target.item);
        editing::undo(&ctx, Id::unique((&window, "source_text")), &mut e.source, false);
        assert_eq!(e.source, "typed while saving");
        storage::clear_grid(&scope).unwrap();
    }

    #[test]
    fn line_diff_preserves_unchanged_text_and_the_final_newline() {
        let rows = diff("first\nold\nlast", "first\nnew\nlast\n").unwrap();
        assert!(matches!(
            rows.as_slice(),
            [(Kind::Same, a), (Kind::Removed, b), (Kind::Added, c), (Kind::Same, d), (Kind::Added, e)]
                if a == "first" && b == "old" && c == "new" && d == "last" && e.is_empty()
        ));
    }
}
