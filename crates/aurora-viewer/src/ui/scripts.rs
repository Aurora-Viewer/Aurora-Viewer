// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llscripteditor.cpp, newview/llscripteditor.h
//     Copyright (C) 2012, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Shared inventory / object script editors (LLPreviewLSL,
//! LLLiveLSLEditor and LLScriptEdCore, Firestorm indra/newview,
//! originally LGPL 2.1). Each document owns its pending requests and
//! saved snapshot, so late replies cannot replace another editor's text.

use super::widgets::{Floater, flat_button};
use crate::theme::Palette;
use aurora_net::scripts::{CompileTarget, MAX_SOURCE, ScriptOptions, ScriptSaved, ScriptTarget};
use egui::Vec2;
use uuid::Uuid;

mod arg_pills;
pub mod backup;
mod breadcrumb;
mod colors;
mod completion;
mod debug;
mod dialogs;
pub(crate) mod editing;
mod experiences;
mod files;
pub(crate) use files::live_folder;
mod focus;
mod folding;
mod graphemes;
mod history;
mod indent;
mod live_diagnostics;
pub(crate) use history::{
    STORE_ENTRY as HISTORY_STORE_ENTRY, Scope as HistoryScope, disable_writes as disable_history_writes,
    enable_writes as enable_history_writes, flush_storage as flush_history_storage, vault_lock as history_vault_lock,
    writes_disabled as history_writes_disabled,
};
mod preprocessor;
pub mod recovery;
mod reference;
pub mod settings;
mod syntax;
mod view;
pub use focus::{completion_source_focused, editor_focused};
pub(crate) use graphemes::align as align_to_character;
pub(crate) use indent::{edit_scoped as edit_code, read_only as show_code};
pub(crate) use syntax::highlight as highlight_lsl;

/// The one editor window all open scripts share, as document tabs.
/// Each document keeps its own `script_editor_<object>_<item>` key for
/// its source field (caret, selection, undo history), only the window
/// is common.
pub(super) const WINDOW_ID: &str = "script_editor";

pub enum Action {
    Debug,
    LocalHistory(ScriptTarget),
    /// Rename only the inventory/task item metadata, never the source text.
    Rename {
        target: ScriptTarget,
        name: String,
    },
    Include {
        request: Uuid,
        name: String,
    },
    /// Paste the system clipboard into this source field, as Ctrl+V does.
    Paste(egui::Id),
    SettingsChanged,
    Save {
        request: Uuid,
        target: ScriptTarget,
        options: ScriptOptions,
        source: String,
    },
    Reload {
        request: Uuid,
        target: ScriptTarget,
    },
    Experiences {
        request: Uuid,
        target: ScriptTarget,
    },
    Running {
        target: ScriptTarget,
        running: bool,
    },
    /// Select this object in the world and open it in the Edit tool
    /// (the breadcrumb container crumb's click).
    SelectObject(Uuid),
    /// Open this inventory folder in the inventory, selected and
    /// expanded (the breadcrumb folder crumb's click).
    OpenFolder(Uuid),
    Reset(ScriptTarget),
    QueryRunning(ScriptTarget),
}

struct PendingSave {
    request: Uuid,
    source: String,
    compile: CompileTarget,
    experience: Option<Uuid>,
    running: bool,
    recovery: bool,
    run_intent_revision: u64,
    /// The clear epoch when the save was submitted, with the scope it was
    /// read from: becomes the new baseline's epoch on acknowledgement
    /// only when that scope is the acknowledgement's scope, so epochs
    /// from different scopes are never compared by bare number.
    clear_epoch: Option<(HistoryScope, u64)>,
}

/// How the current status word should read in the strip over the source.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum StatusTone {
    /// Progress: saving, loading, preprocessing.
    #[default]
    Plain,
    /// Done: a saved script, a file outcome.
    Good,
    /// Something the reader should act on, or at least not miss.
    Bad,
}

pub struct Editor {
    pub target: ScriptTarget,
    /// Inventory list that opened this editor, if any.
    pub(crate) inventory_owner: Option<egui::Id>,
    pub name: String,
    /// The container the script lives in (its object's name, or its
    /// inventory folder's), set when it opens there; empty when
    /// unknown, and the breadcrumb then starts at the script itself.
    pub(crate) container: String,
    /// The inventory folder `container` names (nil for an object
    /// script, whose container crumb selects the object instead):
    /// clicking the folder crumb opens this folder in the inventory.
    pub(crate) container_folder: Uuid,
    pub source: String,
    highlighter: syntax::Highlighter,
    colors: colors::State,
    folding: folding::State,
    baseline: String,
    loaded: bool,
    loading: Option<Uuid>,
    saving: Option<PendingSave>,
    pub can_read: bool,
    pub can_edit: bool,
    pub can_reset: bool,
    pub history_allowed: bool,
    /// The scope the baseline text belongs to: loaded under it, or last
    /// saved under it. Only a baseline from the current scope may seed
    /// that scope's history.
    baseline_scope: Option<HistoryScope>,
    /// The scope's clear epoch when the baseline was set. A clear
    /// elsewhere moves it on; a moved-on epoch means the baseline
    /// predates that clear and must not seed the history. Ordinary
    /// saves elsewhere do not move it.
    baseline_clear_epoch: Option<u64>,
    /// Scope+epoch captured when the current load started, applied to
    /// the baseline only when that load completes.
    pub(crate) loading_clear_epoch: Option<(HistoryScope, u64)>,
    pub compile: CompileTarget,
    baseline_compile: CompileTarget,
    experience: experiences::State,
    lua_scripts: bool,
    running: Option<bool>,
    requested_running: Option<bool>,
    running_confirmation_retry: bool,
    run_intent_revision: u64,
    // Keep the requested state when the simulator stops a failed compile.
    resume_running: bool,
    recovery_choice_explicit: bool,
    compile_failure_stop_pending: bool,
    recovery_in_flight: Option<bool>,
    running_correction: Option<bool>,
    status: String,
    status_tone: StatusTone,
    errors: Vec<String>,
    /// This editor's own words for the output console, waiting to be
    /// drained into the editors' store: (when, text, is an error, the
    /// source line it names). Every `good` and `fail` word lands here
    /// beside the strip it also sets.
    output_pending: Vec<(std::time::SystemTime, String, bool, Option<usize>, usize, bool)>,
    compile_failed: bool,
    close_prompt: bool,
    close_after_save: bool,
    /// A save asked to close this document after its acknowledgement
    /// did not close it (refused, or compiled with errors): a window
    /// close in progress stops instead of closing over the failure.
    save_close_failed: bool,
    closed: bool,
    raise: bool,
    tools: view::Tools,
    recompile_allowed: bool,
    processor_settings: settings::ScriptSettings,
    processor_environment: preprocessor::Environment,
    processing: Option<preprocessor::Job>,
}

impl Editor {
    /// A progress word for the strip over the source: a new word brings
    /// the strip back even if the last one was put away.
    fn say(&mut self, text: impl Into<String>) {
        self.status = text.into();
        self.status_tone = StatusTone::Plain;
        self.tools.strip_put_away = None;
    }

    /// A done word for the strip over the source, kept in the output
    /// console too.
    fn good(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.output_pending
            .push((std::time::SystemTime::now(), text.clone(), false, None, 0, false));
        self.status = text;
        self.status_tone = StatusTone::Good;
        self.tools.strip_put_away = None;
    }

    /// A failure for the strip over the source, replacing any ordinary
    /// word, kept in the output console too.
    fn fail(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.output_pending
            .push((std::time::SystemTime::now(), text.clone(), true, None, 0, false));
        self.status = text;
        self.status_tone = StatusTone::Bad;
        self.tools.strip_put_away = None;
    }

    /// No word at all: the strip then only carries a standing condition.
    fn clear_status(&mut self) {
        self.status.clear();
        self.status_tone = StatusTone::Plain;
        self.tools.strip_put_away = None;
    }

    /// SLua source: Lua colors, words and help.
    fn lua(&self) -> bool {
        self.compile == CompileTarget::Luau
    }

    /// The number of the first line: Lua counts from 1, LSL from 0
    /// (LLScriptEditor::drawLineNumbers, LLScriptEdCore::updateDynamicHelp).
    fn first_line(&self) -> usize {
        usize::from(self.lua())
    }

    fn dirty(&self) -> bool {
        self.loaded && (self.source != self.baseline || self.compile != self.baseline_compile || self.experience.dirty())
    }

    /// Whether the baseline text was loaded or last saved under `scope`.
    pub(crate) fn history_baseline_is(&self, scope: &HistoryScope) -> bool {
        self.baseline_scope.as_ref() == Some(scope)
    }

    fn can_save(&self) -> bool {
        self.can_compile() && (self.dirty() || self.compile_failed || self.recompile_allowed)
    }

    /// Save's rules without the need for a change: Recompile (#5490) sends
    /// the same text to be compiled again, only where Save could send it.
    fn can_compile(&self) -> bool {
        self.loaded
            && self.can_edit
            && !self.colors.active()
            && self.saving.is_none()
            && self.loading.is_none()
            && (self.target.object.is_nil()
                || (self.running.is_some() && self.experience.selected.is_some() && self.experience.loading.is_none()))
            && self.source.len() <= MAX_SOURCE
    }

    fn save(&mut self) -> Option<Action> {
        if !self.can_save() {
            return None;
        }
        self.submit()
    }

    /// Compile the script again even when it is unchanged (#5490), as Save
    /// does with "Allow recompilation without source changes" on, without
    /// needing the preprocessor. An Aurora addition: Firestorm's editor
    /// recompiles only through that setting or Build › Scripts.
    fn recompile(&mut self) -> Option<Action> {
        if !self.can_compile() {
            return None;
        }
        self.submit()
    }

    fn request_running(&mut self, running: bool) {
        self.run_intent_revision = self.run_intent_revision.wrapping_add(1);
        self.requested_running = Some(running);
        self.running_confirmation_retry = true;
        self.recovery_in_flight = None;
        self.running_correction = None;
        if self.compile_failed {
            self.resume_running = running;
            self.recovery_choice_explicit = true;
            self.compile_failure_stop_pending = false;
        }
    }

    fn running_refused(&mut self, running: bool) {
        if self.requested_running != Some(running) {
            return;
        }
        self.requested_running = None;
        self.running_confirmation_retry = false;
        if self.compile_failed && self.recovery_choice_explicit {
            self.resume_running = self.running.unwrap_or(false);
            self.recovery_choice_explicit = false;
            self.compile_failure_stop_pending = false;
        }
    }

    fn running_unavailable(&mut self, running: bool) {
        if self.requested_running == Some(running) {
            self.requested_running = None;
            self.running_confirmation_retry = false;
        }
    }

    fn set_resume_running(&mut self, running: bool) {
        self.run_intent_revision = self.run_intent_revision.wrapping_add(1);
        self.requested_running = None;
        self.running_confirmation_retry = false;
        self.resume_running = running;
        self.recovery_choice_explicit = true;
        self.compile_failure_stop_pending = false;
    }

    fn submit(&mut self) -> Option<Action> {
        let request = Uuid::new_v4();
        let running = if self.compile_failed {
            self.resume_running
        } else {
            self.requested_running
                .or(self.recovery_in_flight)
                .unwrap_or(self.running.unwrap_or(false))
        };
        self.saving = Some(PendingSave {
            request,
            source: self.source.clone(),
            compile: self.compile,
            experience: self.experience.selected,
            running,
            recovery: self.compile_failed || self.recovery_in_flight.is_some(),
            run_intent_revision: self.run_intent_revision,
            clear_epoch: self
                .baseline_scope
                .as_ref()
                .and_then(|scope| history::History::clear_epoch_of(scope).ok().map(|epoch| (scope.clone(), epoch))),
        });
        self.say(aurora_i18n::tr!("script-saving"));
        self.errors.clear();
        self.tools.error_in_source.clear();
        self.tools.diagnostics_processed = false;
        // the LSL preprocessor would mangle SLua source
        if self.processor_settings.preprocessor && self.compile != CompileTarget::Luau {
            self.say(aurora_i18n::tr!("script-preproc-processing"));
            self.processing = Some(preprocessor::start(
                self.source.clone(),
                self.name.clone(),
                self.processor_settings.clone(),
                self.processor_environment.clone(),
            ));
            return None;
        }
        Some(Action::Save {
            request,
            target: self.target,
            options: ScriptOptions {
                compile: self.compile,
                running,
                experience: self.experience.selected.unwrap_or_default(),
            },
            source: self.source.clone(),
        })
    }
}

/// One editor window in single-window mode: its tabs in order, the
/// one on show, and that window's own tab-bar, focus and close state.
/// Documents live in `Editors::documents` either way (identity is
/// object plus item, so two scripts of one name stay independent);
/// a window only holds targets in its chosen order.
struct EditorWindow {
    /// The floater's id: the shared `WINDOW_ID` for the first group,
    /// `script_editor_group_<n>` for later ones (detached windows).
    id: String,
    tabs: Vec<ScriptTarget>,
    /// The tab on show in this window.
    selected: Option<ScriptTarget>,
    /// Give the keyboard to this window's selected source at its
    /// next drawing, without moving its caret (a tab switch, a
    /// reopened script, the neighbour of a closed tab).
    focus_selected: bool,
    /// This window's close cross was pressed while its tabs were
    /// still unsaved: they are asked one at a time, and Cancel
    /// stops the whole operation.
    closing: bool,
    /// The tab a close operation keeps ("Close other tabs"): it is
    /// neither prompted nor closed with the rest, and Cancel gives
    /// it the selection back.
    close_keep: Option<ScriptTarget>,
    /// This window's tab bar state (scroll, rects, drag).
    tabs_state: view::TabBarState,
    /// Its tabs as last built for the bar, rebuilt only when a
    /// tab's target, name or dirty state changes (no per-frame
    /// name clones).
    tab_infos: Vec<view::TabInfo>,
    /// This window's split view, if its source area shows two
    /// documents side by side (see `view::SplitState`).
    split: Option<view::SplitState>,
}

impl EditorWindow {
    fn new(id: String) -> Self {
        Self {
            id,
            tabs: Vec::new(),
            selected: None,
            focus_selected: false,
            closing: false,
            close_keep: None,
            tabs_state: view::TabBarState::default(),
            tab_infos: Vec::new(),
            split: None,
        }
    }
}

pub struct Editors {
    pub documents: Vec<Editor>,
    /// Single window mode (the tabs preference, synced from the
    /// settings each frame): every script shares one or more tabbed
    /// windows (`windows`); off, each script keeps its own window
    /// as before.
    single_window: bool,
    /// The tabbed editor windows (single-window mode only; empty
    /// with separate windows). Every open document is in exactly
    /// one window's `tabs`.
    windows: Vec<EditorWindow>,
    /// Index into `windows` of the window new scripts open in and
    /// demo helpers drive: the last one selected in or focussed.
    active_window: usize,
    /// Counter for detached groups' floater ids.
    next_group: u32,
    /// The selection kept across separate-windows mode: with each
    /// script in its own window it has no meaning while there, and
    /// is the way back into single-window mode.
    separate_selected: Option<ScriptTarget>,
    /// A tab being dragged, across windows (see `resolve_tab_drop`).
    drag_tab: Option<view::TabDrag>,
    panels: dialogs::Panels,
    debug: debug::Debug,
    includes: std::collections::HashMap<Uuid, PendingInclude>,
    pub agent: Uuid,
    pub agent_name: String,
    /// The region runs SLua: the Lua compile targets can be chosen.
    pub lua_scripts: bool,
    /// The account's folder of copies of the unsaved scripts (backup.rs);
    /// `None` keeps none.
    pub backup_dir: Option<std::path::PathBuf>,
    pub backups: backup::Book,
    /// The saves of scripts sent to the external editor, for the editor
    /// sync (`crate::editor_sync`), taken once a frame.
    compiled: Vec<Compiled>,
    /// The output console's lines, oldest first: what scripts said and
    /// what the editors themselves reported.
    console_lines: std::collections::VecDeque<ConsoleEntry>,
    /// How far the world's console store has been read; lines at or
    /// before this moment are already here.
    console_seen: Option<u64>,
    /// The console panel's own state (open, filter, scope), shared by
    /// every editor window of this session.
    console_panel: view::ConsolePanelState,
    history: history::History,
}

impl Default for Editors {
    fn default() -> Self {
        Self {
            documents: Vec::new(),
            single_window: settings::SINGLE_WINDOW_DEFAULT,
            windows: Vec::new(),
            active_window: 0,
            next_group: 1,
            separate_selected: None,
            drag_tab: None,
            panels: dialogs::Panels::default(),
            debug: debug::Debug::default(),
            includes: std::collections::HashMap::new(),
            agent: Uuid::default(),
            agent_name: String::new(),
            lua_scripts: false,
            backup_dir: None,
            backups: backup::Book::default(),
            compiled: Vec::new(),
            console_lines: std::collections::VecDeque::new(),
            console_seen: None,
            console_panel: view::ConsolePanelState::default(),
            history: history::History::default(),
        }
    }
}

/// A script sent to the external editor (or on its way there), which the
/// editor sync may let an editor follow.
pub struct Synced<'a> {
    pub target: ScriptTarget,
    pub name: &'a str,
    pub lua: bool,
    pub can_edit: bool,
}

/// A save's result (LLScriptEdContainer::sendCompileResults).
#[derive(Debug, Clone, PartialEq)]
pub struct Compiled {
    pub target: ScriptTarget,
    pub compiled: bool,
    /// An object's script runs; false in the inventory.
    pub running: bool,
    pub errors: Vec<String>,
    pub lua: bool,
}

/// Saves kept for the editor sync between two frames.
const MAX_COMPILED: usize = 32;

/// Lines the output console keeps: a chatty script cannot grow it
/// without end.
const CONSOLE_MAX: usize = 500;

/// One line of the output console under the source: what a script
/// said to its owner, a run-time error, or a word of the editor
/// itself (a save, a compile result, a failure).
#[derive(Debug, Clone, PartialEq)]
pub struct ConsoleEntry {
    pub time: std::time::SystemTime,
    pub from: String,
    pub text: String,
    /// A run-time error, a compile error or a failure, drawn in the
    /// error colour; the rest in the ordinary ink.
    pub error: bool,
    /// The open script the line belongs to or names, when there is
    /// one: clicking the line shows that script.
    pub target: Option<ScriptTarget>,
    /// The source line the line names (a compiler error's), counted
    /// as the source counts its lines for that editor.
    pub line: Option<usize>,
    /// The column the line names, when the error carries one.
    pub column: usize,
    /// The location is in the preprocessed text, not the source:
    /// clicking the row switches the editor to that view (the
    /// Problems panel's handling).
    pub processed: bool,
    /// The object that sent the line (the editor's own words carry
    /// their script's object): the panel's "this object" scope keeps
    /// only these.
    pub object: Uuid,
}

/// The source line a compiler error names, from its leading "(123)"
/// or "123:" shape; None when it does not start with one.
fn error_line_of(text: &str) -> Option<usize> {
    if let Some(rest) = text.strip_prefix('(') {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return digits.parse().ok();
    }
    let end = text.find(':')?;
    text[..end].trim().parse().ok()
}

struct PendingInclude {
    owner: ScriptTarget,
    asset: Uuid,
    reply: std::sync::mpsc::Sender<Result<preprocessor::Include, String>>,
}

impl Editors {
    pub fn show_debug(&mut self, ctx: &egui::Context, p: &Palette, messages: &mut crate::world::script_debug::Messages) {
        self.debug.show(ctx, p, messages);
    }
    pub fn open_debug(&mut self) {
        self.debug.open = true;
    }
    /// Show the console panel's Problems view (the demo's diagnostics scene).
    pub fn show_problems(&mut self) {
        self.console_panel.problems = true;
    }

    /// Copy the unsaved scripts (backup.rs), at most every
    /// `backup::INTERVAL`, off the frame thread.
    pub fn back_up(&mut self) {
        self.back_up_now(false);
    }

    /// The viewer closing: as [`Self::back_up`], and a copy whose last
    /// write was refused is tried again now rather than at the interval.
    pub fn back_up_before_exit(&mut self) {
        self.back_up_now(backup::any_refused());
    }

    fn back_up_now(&mut self, force: bool) {
        let docs = self.documents.iter().map(|e| backup::Doc {
            target: e.target,
            name: &e.name,
            source: &e.source,
            unsaved: e.loaded && e.source != e.baseline,
            editable: e.loaded && e.can_edit,
        });
        let jobs = self
            .backups
            .plan(self.backup_dir.as_deref(), docs, std::time::Instant::now(), force);
        backup::run(jobs);
    }

    /// The scripts sent to the external editor.
    pub fn synced(&self) -> impl Iterator<Item = Synced<'_>> {
        self.documents
            .iter()
            .filter(|e| !e.closed && (e.tools.external.is_some() || e.tools.external_starting))
            .map(|e| Synced {
                target: e.target,
                name: &e.name,
                lua: e.lua(),
                can_edit: e.can_edit,
            })
    }

    /// The saves since the last call.
    pub fn take_compiled(&mut self) -> Vec<Compiled> {
        std::mem::take(&mut self.compiled)
    }

    /// The selected document's place in the documents list: the
    /// active window's selection in single-window mode, the kept
    /// selection in separate-windows mode.
    fn selected_index(&self) -> Option<usize> {
        let want = if self.single_window {
            self.windows.get(self.active_window).and_then(|w| w.selected)?
        } else {
            self.separate_selected?
        };
        self.documents.iter().position(|e| e.target == want)
    }

    /// The index of the window holding `target`'s tab, if any.
    fn window_of(&self, target: ScriptTarget) -> Option<usize> {
        self.windows
            .iter()
            .position(|w| w.tabs.contains(&target) || w.split.as_ref().is_some_and(|s| s.tabs.contains(&target)))
    }

    /// Every tab of a window, both panes' lists in pane order.
    fn window_tabs(&self, wi: usize) -> Vec<ScriptTarget> {
        let w = &self.windows[wi];
        let mut tabs = w.tabs.clone();
        if let Some(split) = &w.split {
            tabs.extend(split.tabs.iter().copied());
        }
        tabs
    }

    /// Whether `target` sits in window `wi`'s right pane list.
    fn in_right_pane(&self, wi: usize, target: ScriptTarget) -> bool {
        self.windows[wi].split.as_ref().is_some_and(|s| s.tabs.contains(&target))
    }

    /// The active window, creating the shared one when there is
    /// none yet (the first script opened, or the first after every
    /// window closed).
    fn ensure_window(&mut self) -> usize {
        if self.windows.is_empty() {
            self.windows.push(EditorWindow::new(WINDOW_ID.into()));
            self.active_window = 0;
        }
        if self.active_window >= self.windows.len() {
            self.active_window = self.windows.len() - 1;
        }
        self.active_window
    }

    /// The active window's id, taken before windows are removed so
    /// the active window can be found again afterwards by identity,
    /// not by the index it happened to have.
    fn active_window_id(&self) -> Option<String> {
        self.windows.get(self.active_window).map(|w| w.id.clone())
    }

    fn repair_active_after_removal(&mut self, active_id: Option<String>) {
        if let Some(pos) = active_id.and_then(|id| self.windows.iter().position(|w| w.id == id)) {
            self.active_window = pos;
        } else if self.active_window >= self.windows.len() {
            self.active_window = self.windows.len().saturating_sub(1);
        }
    }

    /// The tab that takes `target`'s place within its window once
    /// it is gone: its right neighbour in that window, else its
    /// left one.
    fn neighbor_in(&self, wi: usize, target: ScriptTarget) -> Option<ScriptTarget> {
        let w = self.windows.get(wi)?;
        let list: &[ScriptTarget] = if w.split.as_ref().is_some_and(|s| s.tabs.contains(&target)) {
            &w.split.as_ref().expect("checked above").tabs
        } else {
            &w.tabs
        };
        let at = list.iter().position(|t| *t == target)?;
        let alive = |t: &ScriptTarget| self.documents.iter().any(|e| e.target == *t && !e.closed);
        list[at + 1..]
            .iter()
            .copied()
            .find(|t| alive(t))
            .or_else(|| list[..at].iter().rev().copied().find(|t| alive(t)))
    }

    /// The document the demo helpers drive: the selected one, or the
    /// first while none is selected yet.
    fn demo_index(&self) -> Option<usize> {
        self.selected_index().or(if self.documents.is_empty() { None } else { Some(0) })
    }

    fn demo_doc(&mut self) -> Option<&mut Editor> {
        let index = self.demo_index()?;
        self.documents.get_mut(index)
    }

    fn demo_doc_ref(&self) -> Option<&Editor> {
        self.documents.get(self.demo_index()?)
    }

    /// Show another document's tab. The document left behind keeps its
    /// draft, caret, selection, scroll and Source/Preprocessed view;
    /// only its half-kept colour preview is cancelled, as a window
    /// switch cancels it, and the shared Find stops following it. The
    /// keyboard goes to the newly shown source at its next drawing,
    /// caret unmoved.
    fn select_tab(&mut self, target: ScriptTarget) {
        if !self.single_window {
            // Each script has its own window: showing one raises it.
            if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
                e.raise = true;
            }
            return;
        }
        if !self.documents.iter().any(|e| e.target == target) {
            return;
        }
        let Some(wi) = self.window_of(target) else {
            return;
        };
        self.active_window = wi;
        // The tab's own pane shows it and becomes active.
        let right_pane = self.in_right_pane(wi, target);
        let outgoing = if right_pane {
            self.windows[wi].split.as_ref().map(|s| s.right)
        } else {
            self.windows[wi].selected
        };
        if outgoing == Some(target) {
            if right_pane {
                if let Some(split) = self.windows[wi].split.as_mut() {
                    split.right_active = true;
                    split.tabs_state.reveal = true;
                }
            } else {
                if let Some(split) = self.windows[wi].split.as_mut() {
                    split.right_active = false;
                }
                self.windows[wi].tabs_state.reveal = true;
            }
            self.windows[wi].focus_selected = true;
            return;
        }
        if let Some(outgoing) = outgoing
            && let Some(e) = self.documents.iter_mut().find(|e| e.target == outgoing)
        {
            e.colors.cancel(&mut e.source);
            // Leaving a tab that asked to close cancels its own
            // prompt (the prompt belongs to the tab on show) — unless
            // a close of this window is running it: cancelling there
            // made the dialog vanish for a frame, then the sequence
            // re-prompted and snapped the view back (the flicker).
            if !self.windows[wi].closing {
                e.close_prompt = false;
            }
        }
        if right_pane {
            let split = self.windows[wi].split.as_mut().expect("tab is in the right list");
            split.right = target;
            split.right_active = true;
            split.tabs_state.reveal = true;
        } else {
            self.windows[wi].selected = Some(target);
            if let Some(split) = self.windows[wi].split.as_mut() {
                split.right_active = false;
            }
            self.windows[wi].tabs_state.reveal = true;
        }
        self.panels.search.open = false;
        self.windows[wi].focus_selected = true;
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
            e.tools.restore_scroll = true;
        }
    }

    /// What a click in the output console asked for: empty the store,
    /// or show the script a line names at the line it names (the
    /// compiler counts its lines from 1, so the caret lands on the
    /// line it counted).
    fn apply_console_pick(&mut self, ctx: &egui::Context, pick: Option<view::ConsolePick>) {
        match pick {
            Some(view::ConsolePick::Clear) => self.console_lines.clear(),
            Some(view::ConsolePick::OpenAt(target, line, column, processed)) => {
                self.select_tab(target);
                // Selecting shows the tab but does not un-minimize its
                // window (the single-window branch of select_tab sets no
                // raise): queue it so a minimized detached window
                // expands for the jump, as in separate-windows mode.
                if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
                    e.raise = true;
                }
                if let Some(line) = line
                    && let Some(e) = self.documents.iter_mut().find(|e| e.target == target)
                {
                    // The Problems panel's handling: a location in the
                    // preprocessed text switches the editor to that
                    // view, and the offset counts lines the way the
                    // shown text does (CRLF included).
                    e.tools.processed = processed && e.tools.diagnostics_processed && !e.tools.processed_source.is_empty();
                    let shown = if e.tools.processed { &e.tools.processed_source } else { &e.source };
                    let at = editing::line_cursor(shown, line.saturating_sub(1), column);
                    e.tools.scroll_to_cursor = true;
                    let base = format!("script_editor_{}_{}", target.object, target.item);
                    let mut sid = egui::Id::unique((&base, "source_text"));
                    if e.tools.processed {
                        sid = sid.with("processed");
                    }
                    editing::select(ctx, sid, at..at, true);
                }
            }
            None => {}
        }
    }

    /// The save prompt belongs to one document at a time.
    fn prompt_only(&mut self, target: ScriptTarget) {
        for e in &mut self.documents {
            e.close_prompt = e.target == target;
        }
    }

    /// The unsaved-changes prompt for one document: Save (the tab
    /// closes only once its save is acknowledged compiled), Discard,
    /// Cancel. Returns true when Cancelled (the button, or the
    /// prompt's own close cross): a close operation in progress stops.
    fn close_prompt_dialog(ctx: &egui::Context, p: &Palette, e: &mut Editor, actions: &mut Vec<Action>, floater_id: &str) -> bool {
        let mut prompt_open = true;
        let mut cancelled = false;
        Floater::new(
            floater_id,
            aurora_i18n::tr!("ui-inventory-dialogs-save-changes"),
            ctx.content_rect().center() - Vec2::new(220.0, 90.0),
            Vec2::new(440.0, 180.0),
        )
        .fixed()
        .show(ctx, p, &mut prompt_open, |ui| {
            ui.label(aurora_i18n::tr!("ui-inventory-dialogs-this-document-has-unsaved-changes"));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(e.can_save(), |ui| flat_button(ui, p, aurora_i18n::tr!("common-save")))
                    .inner
                    .clicked()
                {
                    let action = e.save();
                    if e.saving.is_some() {
                        e.close_after_save = true;
                        e.close_prompt = false;
                        actions.extend(action);
                    }
                }
                if ui
                    .add_enabled_ui(e.saving.is_none(), |ui| flat_button(ui, p, aurora_i18n::tr!("script-discard")))
                    .inner
                    .clicked()
                {
                    e.closed = true;
                    e.close_prompt = false;
                }
                if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                    e.close_prompt = false;
                    e.close_after_save = false;
                    cancelled = true;
                }
            });
        });
        if !prompt_open {
            e.close_prompt = false;
            e.close_after_save = false;
            cancelled = true;
        }
        cancelled
    }

    /// Ask one document to close: a clean one closes at once, an
    /// unsaved (or still saving) one is shown and prompted, as the
    /// window's close cross prompted its own window.
    fn request_close(&mut self, target: ScriptTarget) {
        let Some(e) = self.documents.iter().find(|e| e.target == target) else {
            return;
        };
        if e.dirty() || e.saving.is_some() {
            self.select_tab(target);
            self.prompt_only(target);
        } else if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
            e.closed = true;
        }
    }

    /// "Close other tabs" in `keep`'s window: the window's clean
    /// ones close at once, the unsaved ones are prompted in turn
    /// (the window-close machinery, keeping this tab), and Cancel
    /// stops it with this tab shown again.
    fn request_close_others(&mut self, keep: ScriptTarget) {
        let Some(wi) = self.window_of(keep) else {
            return;
        };
        let tabs = self.window_tabs(wi);
        for e in &mut self.documents {
            if tabs.contains(&e.target) && e.target != keep && !e.dirty() && e.saving.is_none() {
                e.closed = true;
            }
        }
        self.windows[wi].closing = true;
        self.windows[wi].close_keep = Some(keep);
        self.advance_window_close(wi);
    }

    /// "Close all tabs" of one window: the same turn-by-turn prompt
    /// over that window's tabs.
    fn request_close_all(&mut self, wi: usize) {
        if wi < self.windows.len() {
            self.windows[wi].closing = true;
            self.windows[wi].close_keep = None;
            self.advance_window_close(wi);
        }
    }

    /// A tab dragged to `to` among its window's tabs without it
    /// takes that place in that window's tab order. Selection is
    /// by identity, so it already follows the tab.
    fn move_tab(&mut self, target: ScriptTarget, to: usize) {
        let Some(wi) = self.window_of(target) else {
            return;
        };
        let tabs = if self.in_right_pane(wi, target) {
            &mut self.windows[wi].split.as_mut().expect("right list checked").tabs
        } else {
            &mut self.windows[wi].tabs
        };
        let Some(from) = tabs.iter().position(|t| *t == target) else {
            return;
        };
        let t = tabs.remove(from);
        let to = to.min(tabs.len());
        tabs.insert(to, t);
    }

    /// A fresh floater id for a detached window: the shared
    /// `WINDOW_ID` while no window holds it, else a numbered group.
    fn new_group_id(&mut self) -> String {
        if self.windows.iter().all(|w| w.id != WINDOW_ID) {
            return WINDOW_ID.into();
        }
        let id = format!("script_editor_group_{}", self.next_group);
        self.next_group += 1;
        id
    }

    /// Move `target`'s tab to window `wi`'s left pane at `index`
    /// among that pane's tabs without it, selecting it there.
    fn move_tab_to_window(&mut self, target: ScriptTarget, wi: usize, index: usize) {
        self.move_tab_to_pane(target, wi, false, index);
    }

    /// Move `target`'s tab into window `wi`'s right (`right`) or left
    /// pane at `index` among that pane's tabs without it, showing it
    /// there. The pane it left keeps its neighbour; a window left
    /// with no tabs at all goes away. The document itself does not
    /// move or reload.
    fn move_tab_to_pane(&mut self, target: ScriptTarget, wi: usize, right: bool, index: usize) {
        if wi >= self.windows.len() || !self.single_window {
            return;
        }
        let Some(from) = self.window_of(target) else {
            return;
        };
        if from == wi {
            if self.in_right_pane(wi, target) == right {
                self.move_tab(target, index);
            } else if right {
                let w = &mut self.windows[wi];
                let pos = w.tabs.iter().position(|t| *t == target).expect("in the left list");
                let was_selected = w.selected == Some(target);
                w.tabs.remove(pos);
                if was_selected {
                    w.selected = if w.tabs.is_empty() {
                        None
                    } else {
                        Some(w.tabs[pos.min(w.tabs.len() - 1)])
                    };
                }
                if w.split.is_none() {
                    if w.tabs.is_empty() {
                        w.tabs.push(target);
                        w.selected = Some(target);
                    } else {
                        w.split = Some(view::SplitState::new(target));
                    }
                } else if w.tabs.is_empty() {
                    // The left list emptied (this was its last tab,
                    // dragged onto the right): the panes merge back
                    // into one, the right list becoming the window's
                    // tabs with the dragged tab at its drop place.
                    let mut split = w.split.take().expect("checked above");
                    let at = index.min(split.tabs.len());
                    split.tabs.insert(at, target);
                    w.tabs = split.tabs;
                    w.selected = Some(target);
                } else if let Some(split) = w.split.as_mut() {
                    let at = index.min(split.tabs.len());
                    split.tabs.insert(at, target);
                }
            } else {
                let w = &mut self.windows[wi];
                if let Some(split) = w.split.as_mut() {
                    split.tabs.retain(|t| *t != target);
                }
                let at = index.min(w.tabs.len());
                w.tabs.insert(at, target);
                if w.split.as_ref().is_some_and(|s| s.tabs.is_empty()) {
                    w.split = None;
                }
            }
            self.select_tab(target);
            return;
        }
        let dest_id = self.windows[wi].id.clone();
        let src_id = self.windows[from].id.clone();
        let src_right = self.in_right_pane(from, target);
        if src_right {
            if let Some(split) = self.windows[from].split.as_mut() {
                split.tabs.retain(|t| *t != target);
            }
        } else {
            self.windows[from].tabs.retain(|t| *t != target);
        }
        let src_empty = {
            let w = &self.windows[from];
            w.tabs.is_empty() && w.split.as_ref().is_none_or(|s| s.tabs.is_empty())
        };
        if src_empty {
            self.windows.remove(from);
            if self.active_window >= self.windows.len() {
                self.active_window = self.windows.len().saturating_sub(1);
            }
        } else {
            self.repair_window_selection(from);
            if let Some(pos) = self.windows.iter().position(|w| w.id == src_id) {
                self.repair_split(pos);
            }
        }
        let Some(dest) = self.windows.iter().position(|w| w.id == dest_id) else {
            return;
        };
        if right {
            if self.windows[dest].split.is_none() {
                self.windows[dest].split = Some(view::SplitState::new(target));
            } else {
                let split = self.windows[dest].split.as_mut().expect("checked above");
                let at = index.min(split.tabs.len());
                split.tabs.insert(at, target);
            }
        } else {
            let at = index.min(self.windows[dest].tabs.len());
            self.windows[dest].tabs.insert(at, target);
        }
        self.select_tab(target);
    }

    /// Detach `target`'s tab into a new window of its own at `at`
    /// (or a step past the window it left), sized like that window:
    /// the document itself does not move, reload or lose its place.
    pub fn detach_tab(&mut self, ctx: &egui::Context, target: ScriptTarget, at: Option<egui::Pos2>) {
        let Some(from) = self.window_of(target) else {
            return;
        };
        let src_id = self.windows[from].id.clone();
        let (pos, size) = match at {
            Some(p) => (
                p,
                ctx.memory(|m| m.area_rect(egui::Id::unique(&src_id)))
                    .map_or(Vec2::new(660.0, 520.0), |r| r.size()),
            ),
            None => match ctx.memory(|m| m.area_rect(egui::Id::unique(&src_id))) {
                Some(r) => (r.min + Vec2::new(36.0, 36.0), r.size()),
                None => (egui::pos2(160.0, 140.0), Vec2::new(660.0, 520.0)),
            },
        };
        if self.in_right_pane(from, target) {
            if let Some(split) = self.windows[from].split.as_mut() {
                split.tabs.retain(|t| *t != target);
            }
        } else {
            self.windows[from].tabs.retain(|t| *t != target);
        }
        let src_empty = {
            let w = &self.windows[from];
            w.tabs.is_empty() && w.split.as_ref().is_none_or(|s| s.tabs.is_empty())
        };
        if src_empty {
            self.windows.remove(from);
        } else {
            self.repair_window_selection(from);
            if let Some(pos) = self.windows.iter().position(|w| w.id == src_id) {
                self.repair_split(pos);
            }
        }
        let id = self.new_group_id();
        let mut w = EditorWindow::new(id.clone());
        w.tabs = vec![target];
        w.selected = Some(target);
        w.focus_selected = true;
        self.windows.push(w);
        self.active_window = self.windows.len() - 1;
        self.panels.search.open = false;
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
            e.tools.restore_scroll = true;
        }
        super::widgets::place_floater_at_cursor(ctx, &id, pos, size);
    }

    /// Resolve a tab drag once every window has drawn this frame:
    /// Escape cancels; the primary button going up drops the tab
    /// where the pointer is — reorder in its own bar, move into
    /// the bar under the pointer, append to the window under the
    /// pointer, or detach into a new window at the pointer.
    fn resolve_tab_drop(&mut self, ctx: &egui::Context) {
        let Some(drag) = self.drag_tab.as_ref() else {
            return;
        };
        // The pointer is read in the viewport the press started
        // in: this pass is the viewer's own, which sees no pointer
        // (and no held button) while the drag lives in a window
        // outside it, so reading here dropped the drag the frame
        // it began. Bar rects in that viewport share its points;
        // bars drawn in another viewport cannot be compared with
        // this pointer and are left out below.
        let source_viewport = drag.viewport;
        let (pointer, down, mut escaped) = ctx.input_for(source_viewport, |i| {
            (i.pointer.interact_pos(), i.pointer.primary_down(), i.key_pressed(egui::Key::Escape))
        });
        if source_viewport != egui::ViewportId::ROOT {
            escaped |= ctx.input_for(egui::ViewportId::ROOT, |i| i.key_pressed(egui::Key::Escape));
        }
        if escaped {
            self.drag_tab = None;
            return;
        }
        if down {
            return;
        }
        let d = self.drag_tab.take().expect("drag checked above");
        // The window list may have shifted under the drag (a window
        // reaped, or the mode toggled): a stale source index drops
        // the drag rather than indexing a different window.
        if self.windows.get(d.from_window).is_none() {
            return;
        }
        let Some(pointer) = pointer else {
            return;
        };
        // Recompute the drop from the pointer and this frame's bar
        // and tab rects, not the drag's carried hover state: a bar
        // drawn before the source bar in this frame's loop has not
        // seen torn_off yet, so its recorded hover can lag a frame
        // behind the release (the rects, drawn before this runs,
        // have not).
        let insert_at = |wi: usize, right: bool| {
            let centre = pointer.x - d.grab_dx + d.width / 2.0;
            // The named pane bar's own rects and list answer the count.
            let (rects, list): (Option<&std::collections::HashMap<ScriptTarget, egui::Rect>>, &[ScriptTarget]) = if right {
                match self.windows[wi].split.as_ref() {
                    Some(split) => (Some(&split.tabs_state.rects), &split.tabs),
                    None => (None, &[]),
                }
            } else {
                (Some(&self.windows[wi].tabs_state.rects), &self.windows[wi].tabs)
            };
            list.iter()
                .filter(|t| **t != d.target && rects.and_then(|r| r.get(t)).is_some_and(|r| r.center().x < centre))
                .count()
        };
        // The topmost editor window at the pointer (egui's own layer
        // answer, as in the press-flip gate): overlapping detached
        // windows keep their creation order in `windows`, so the last
        // matching entry is not necessarily the one on top. Only the
        // root viewport's layers answer here; other viewports keep the
        // last-match choice below.
        let topmost_window = if source_viewport == egui::ViewportId::ROOT {
            ctx.layer_id_at(pointer)
                .and_then(|layer| self.windows.iter().position(|w| layer.id == egui::Id::unique(&w.id)))
        } else {
            None
        };
        let pick_window = |candidates: &[usize]| -> Option<usize> {
            candidates
                .iter()
                .copied()
                .find(|wi| Some(*wi) == topmost_window)
                .or_else(|| candidates.last().copied())
        };
        let own_window_on_top = topmost_window.is_none() || topmost_window == Some(d.from_window);
        let origin_bar = if d.from_right {
            self.windows[d.from_window].split.as_ref().and_then(|s| s.tabs_state.bar_rect)
        } else {
            self.windows[d.from_window].tabs_state.bar_rect
        };
        let torn_now = origin_bar.is_some_and(|r| pointer.y < r.top() - 4.0 || pointer.y > r.bottom() + 4.0);
        // Over the other pane's own bar (both panes drawn, so both
        // rects are this frame's): the tab takes that pane.
        if own_window_on_top {
            let (left_rect, right_rect) = self.pane_rects(d.from_window);
            if left_rect.is_some() && right_rect.is_some() {
                let over_right_bar = self.windows[d.from_window]
                    .split
                    .as_ref()
                    .and_then(|s| s.tabs_state.bar_rect)
                    .is_some_and(|r| r.contains(pointer));
                let over_left_bar = self.windows[d.from_window].tabs_state.bar_rect.is_some_and(|r| r.contains(pointer));
                if !d.from_right && over_right_bar {
                    let at = insert_at(d.from_window, true);
                    self.move_tab_to_pane(d.target, d.from_window, true, at);
                    return;
                }
                if d.from_right && over_left_bar {
                    let at = insert_at(d.from_window, false);
                    self.move_tab_to_pane(d.target, d.from_window, false, at);
                    return;
                }
            }
        }
        // Another editor window on top at the pointer: only its drop
        // regions answer — its right bar, its left bar, then its body —
        // never a covered window's, even when a covered window's bar
        // also contains the pointer (the per-category searches below
        // would otherwise pick the covered one). They run only when no
        // topmost editor window was identified at all.
        if let Some(wi) = topmost_window.filter(|wi| *wi != d.from_window) {
            let w = &self.windows[wi];
            let over_right_bar = w
                .split
                .as_ref()
                .and_then(|s| s.tabs_state.bar_rect)
                .is_some_and(|r| r.contains(pointer));
            let over_left_bar = w.tabs_state.bar_rect.is_some_and(|r| r.contains(pointer));
            let over_body = ctx
                .memory(|m| m.area_rect(egui::Id::unique(&w.id)))
                .is_some_and(|r| r.contains(pointer));
            if over_right_bar {
                let at = insert_at(wi, true);
                self.move_tab_to_pane(d.target, wi, true, at);
                return;
            }
            if over_left_bar {
                let at = insert_at(wi, false);
                self.move_tab_to_window(d.target, wi, at);
                return;
            }
            if over_body {
                let right = self.windows[wi].split.is_some() && self.pane_drop_side(wi, pointer) == Some(true);
                let at = if right {
                    self.windows[wi].split.as_ref().expect("checked above").tabs.len()
                } else {
                    self.windows[wi].tabs.len()
                };
                self.move_tab_to_pane(d.target, wi, right, at);
                return;
            }
            self.detach_tab(ctx, d.target, Some(pointer - Vec2::new(d.grab_dx, d.grab_dy)));
            return;
        }
        if topmost_window.is_none() {
            // Another window's bar answers before the reorder shortcut:
            // two windows standing at the same height keep the pointer
            // inside the origin bar's vertical range all the way across,
            // and a drop on the other bar was misread as a reorder here.
            let right_bar_candidates: Vec<usize> = self
                .windows
                .iter()
                .enumerate()
                .filter(|(_, w)| {
                    w.tabs_state.os_viewport == source_viewport
                        && w.split
                            .as_ref()
                            .is_some_and(|s| s.tabs_state.bar_rect.is_some_and(|r| r.contains(pointer)))
                })
                .map(|(wi, _)| wi)
                .collect();
            if let Some(wi) = pick_window(&right_bar_candidates).filter(|wi| *wi != d.from_window) {
                let at = insert_at(wi, true);
                self.move_tab_to_pane(d.target, wi, true, at);
                return;
            }
            let left_bar_candidates: Vec<usize> = self
                .windows
                .iter()
                .enumerate()
                .filter(|(_, w)| w.tabs_state.os_viewport == source_viewport && w.tabs_state.bar_rect.is_some_and(|r| r.contains(pointer)))
                .map(|(wi, _)| wi)
                .collect();
            if let Some(wi) = pick_window(&left_bar_candidates).filter(|wi| *wi != d.from_window) {
                let at = insert_at(wi, false);
                self.move_tab_to_window(d.target, wi, at);
                return;
            }
        }
        if !torn_now {
            // Never left the bar vertically: a reorder in place,
            // wherever horizontally it was let go.
            let at = insert_at(d.from_window, d.from_right);
            self.move_tab(d.target, at);
            return;
        }
        // Over its own window's source: the tab takes the pane it
        // lands on (splitting the window if it was whole). Dragging
        // the left pane's last tab onto the right merges the panes
        // back into one instead (see `move_tab_to_pane`); the menu's
        // "split to the right" keeps `load_into_right_pane`'s swap.
        if own_window_on_top && let Some(right_half) = self.pane_drop_side(d.from_window, pointer) {
            if right_half {
                let w = &self.windows[d.from_window];
                let last_left = w.split.is_some() && w.tabs == [d.target];
                if last_left {
                    let at = w.split.as_ref().expect("checked above").tabs.len();
                    self.move_tab_to_pane(d.target, d.from_window, true, at);
                } else {
                    self.load_into_right_pane(d.from_window, d.target);
                }
            } else {
                self.load_into_left_pane(d.from_window, d.target);
            }
            return;
        }
        // Over another window's body (its bar missed): the tab joins
        // the pane it lands on in a split window (appended to that
        // pane's list), or the left pane when the window is whole.
        // Over the source window's own body the tab was torn out of
        // its bar, so it detaches below instead.
        let body_candidates: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(wi, w)| {
                self.windows[*wi].tabs_state.os_viewport == source_viewport
                    && ctx
                        .memory(|m| m.area_rect(egui::Id::unique(&w.id)))
                        .is_some_and(|r| r.contains(pointer))
            })
            .map(|(wi, _)| wi)
            .collect();
        if topmost_window.is_none()
            && let Some(wi) = pick_window(&body_candidates).filter(|wi| *wi != d.from_window)
        {
            let right = self.windows[wi].split.is_some() && self.pane_drop_side(wi, pointer) == Some(true);
            let at = if right {
                self.windows[wi].split.as_ref().expect("checked above").tabs.len()
            } else {
                self.windows[wi].tabs.len()
            };
            self.move_tab_to_pane(d.target, wi, right, at);
            return;
        }
        // `pointer` is in the source viewport's points: for a drag
        // begun outside the viewer the new window is placed by
        // those same numbers inside it (the screen place of the
        // outside window is not known here).
        self.detach_tab(ctx, d.target, Some(pointer - Vec2::new(d.grab_dx, d.grab_dy)));
    }

    /// One window's tab infos for its bar, rebuilt only when a
    /// tab's target, name or dirty state actually changed (no
    /// name clones on the frames in between).
    fn refresh_tab_infos(&mut self, wi: usize) {
        fn build(documents: &[Editor], list: &[ScriptTarget]) -> Vec<view::TabInfo> {
            list.iter()
                .filter_map(|target| {
                    documents.iter().find(|e| e.target == *target).map(|e| view::TabInfo {
                        target: e.target,
                        name: e.name.clone(),
                        dirty: e.dirty(),
                        lua: e.lua(),
                    })
                })
                .collect()
        }
        fn same(a: &[view::TabInfo], b: &[view::TabInfo]) -> bool {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| x.target == y.target && x.name == y.name && x.dirty == y.dirty && x.lua == y.lua)
        }
        let left_list = self.windows[wi].tabs.clone();
        let left_infos = build(&self.documents, &left_list);
        if !same(&self.windows[wi].tab_infos, &left_infos) {
            self.windows[wi].tab_infos = left_infos;
        }
        if let Some(right_list) = self.windows[wi].split.as_ref().map(|s| s.tabs.clone()) {
            let right_infos = build(&self.documents, &right_list);
            if let Some(split) = self.windows[wi].split.as_mut()
                && !same(&split.tab_infos, &right_infos)
            {
                split.tab_infos = right_infos;
            }
        }
    }

    /// The tab that takes the place of the document at `index` once it
    /// is gone: its right neighbour, else its left one.
    fn neighbor_of(&self, index: usize) -> Option<ScriptTarget> {
        self.documents[index + 1..]
            .iter()
            .find(|e| !e.closed)
            .or_else(|| self.documents[..index].iter().rev().find(|e| !e.closed))
            .map(|e| e.target)
    }

    /// Keep a selection while documents come and go around it: if
    /// the selected one is gone, its neighbour is shown instead —
    /// within its window in single-window mode, globally in
    /// separate-windows mode (where the kept selection is the
    /// way back into single-window mode).
    fn repair_selection(&mut self) {
        if !self.single_window {
            if self.selected_index().is_some() {
                return;
            }
            let was = self.separate_selected;
            self.separate_selected = was
                .and_then(|target| self.documents.iter().position(|e| e.target == target))
                .and_then(|index| self.neighbor_of(index))
                .or_else(|| self.documents.iter().find(|e| !e.closed).map(|e| e.target));
            return;
        }
        for wi in 0..self.windows.len() {
            self.repair_window_selection(wi);
        }
    }

    /// One window's repair (see `repair_selection`).
    fn repair_window_selection(&mut self, wi: usize) {
        let w = &self.windows[wi];
        let alive = |t: &ScriptTarget| self.documents.iter().any(|e| e.target == *t && !e.closed);
        if w.selected.is_some_and(|t| w.tabs.contains(&t) && alive(&t)) {
            return;
        }
        let was = w.selected;
        self.windows[wi].selected = was
            .and_then(|target| self.neighbor_in(wi, target))
            .or_else(|| self.windows[wi].tabs.iter().copied().find(|t| alive(t)));
        if let Some(target) = self.windows[wi].selected {
            self.windows[wi].focus_selected = true;
            self.windows[wi].tabs_state.reveal = true;
            if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
                e.tools.restore_scroll = true;
            }
        }
    }

    /// Keep a window's split honest: each pane shows a live tab of
    /// its own list. A pane whose shown document left (closed,
    /// detached, moved away) takes that document's neighbour in its
    /// own list instead; a pane with none left collapses the split
    /// (or, for the left pane, takes the right pane's shown document
    /// back and collapses, so the window never has no selection).
    fn repair_split(&mut self, wi: usize) {
        let Some(split) = self.windows[wi].split.as_ref() else {
            return;
        };
        let right = split.right;
        let right_tabs = split.tabs.clone();
        let alive = |t: &ScriptTarget| self.documents.iter().any(|e| e.target == *t && !e.closed);
        if self.windows[wi].tabs.is_empty() {
            if let Some(pick) = right_tabs.iter().copied().find(|t| alive(t)) {
                let was_right_active = split.right_active;
                // The whole surviving right list becomes the window's
                // tabs: moving only the shown document would orphan
                // every other right-pane tab (its document would
                // have no tab in any window).
                let w = &mut self.windows[wi];
                w.tabs = right_tabs.iter().copied().filter(|t| alive(t)).collect();
                w.selected = Some(pick);
                w.split = None;
                if was_right_active {
                    w.focus_selected = true;
                }
            }
            return;
        }
        if right_tabs.contains(&right) && alive(&right) {
            return;
        }
        let pick = right_tabs
            .iter()
            .position(|t| *t == right)
            .and_then(|pos| {
                right_tabs[pos + 1..]
                    .iter()
                    .copied()
                    .find(|t| alive(t))
                    .or_else(|| right_tabs[..pos].iter().rev().copied().find(|t| alive(t)))
            })
            .or_else(|| right_tabs.iter().copied().find(|t| alive(t)));
        match pick {
            Some(pick) => {
                let was_right_active = split.right_active;
                if let Some(split) = self.windows[wi].split.as_mut() {
                    split.right = pick;
                }
                if was_right_active {
                    self.windows[wi].focus_selected = true;
                }
            }
            None => {
                let was_right_active = split.right_active;
                self.windows[wi].split = None;
                if was_right_active {
                    self.windows[wi].focus_selected = true;
                }
            }
        }
    }

    /// Show `target` in window `wi`'s right pane, splitting the window
    /// if needed and making the right pane active. A target from the
    /// left pane's list moves there; if it was the left list's only
    /// document, the right pane's shown document swaps back to keep
    /// both panes alive (the drag path merges the panes into one
    /// instead: see `resolve_tab_drop`). A document is never in both
    /// lists.
    fn load_into_right_pane(&mut self, wi: usize, target: ScriptTarget) {
        if wi >= self.windows.len() {
            return;
        }
        if self.in_right_pane(wi, target) {
            self.select_tab(target);
            return;
        }
        if !self.windows[wi].tabs.contains(&target) {
            return;
        }
        self.active_window = wi;
        let w = &mut self.windows[wi];
        let pos = w.tabs.iter().position(|t| *t == target).expect("checked in the left list");
        let was_selected = w.selected == Some(target);
        w.tabs.remove(pos);
        if was_selected {
            w.selected = if w.tabs.is_empty() {
                None
            } else {
                Some(w.tabs[pos.min(w.tabs.len() - 1)])
            };
        }
        if w.split.is_none() {
            if w.tabs.is_empty() {
                // The window's only document: it stays where it was.
                w.tabs.push(target);
                w.selected = Some(target);
                w.focus_selected = true;
                return;
            }
            w.split = Some(view::SplitState::new(target));
        } else if let Some(split) = w.split.as_mut() {
            if w.selected.is_none() {
                // The left list emptied: the right pane's shown
                // document swaps back to the left.
                let old_right = split.right;
                split.tabs.retain(|t| *t != old_right);
                w.tabs.push(old_right);
                w.selected = Some(old_right);
            }
            split.tabs.push(target);
            split.right = target;
            split.right_active = true;
            split.tabs_state.reveal = true;
        }
        w.focus_selected = true;
    }

    /// Show `target` in window `wi`'s left pane, making it active.
    /// Without a split this is an ordinary tab selection; a target
    /// from the right pane's list moves there, collapsing the split
    /// if the right list empties.
    fn load_into_left_pane(&mut self, wi: usize, target: ScriptTarget) {
        if wi >= self.windows.len() {
            return;
        }
        if self.windows[wi].split.is_none() || !self.in_right_pane(wi, target) {
            if self.windows[wi].tabs.contains(&target) || self.windows[wi].split.is_none() {
                self.select_tab(target);
            }
            return;
        }
        self.active_window = wi;
        {
            let w = &mut self.windows[wi];
            if let Some(split) = w.split.as_mut() {
                split.tabs.retain(|t| *t != target);
            }
            w.tabs.push(target);
            w.selected = Some(target);
            if w.split.as_ref().is_some_and(|s| s.tabs.is_empty()) {
                w.split = None;
            }
        }
        self.repair_split(wi);
        let w = &mut self.windows[wi];
        if let Some(split) = w.split.as_mut() {
            split.right_active = false;
        }
        w.tabs_state.reveal = true;
        w.focus_selected = true;
    }

    /// The source rects of a window's panes as last drawn: the left
    /// pane's (its selected document's) and, when split, the right
    /// pane's.
    fn pane_rects(&self, wi: usize) -> (Option<egui::Rect>, Option<egui::Rect>) {
        let w = &self.windows[wi];
        let rect_of = |t: Option<ScriptTarget>| {
            t.and_then(|t| self.documents.iter().find(|e| e.target == t))
                .and_then(|e| e.tools.source_rect)
        };
        let right = w.split.as_ref().and_then(|s| rect_of(Some(s.right)));
        (rect_of(w.selected), right)
    }

    /// Which half of window `wi`'s source area `pointer` is over, for
    /// a tab drop: `Some(true)` the right pane, `Some(false)` the left.
    fn pane_drop_side(&self, wi: usize, pointer: egui::Pos2) -> Option<bool> {
        let (left, right) = self.pane_rects(wi);
        if self.windows[wi].split.is_some() {
            // Split wide draws both panes; narrow draws only the
            // active one (the other's source rect is cleared), so
            // whichever rect is present is the pane landed on.
            if right.is_some_and(|r| r.contains(pointer)) {
                return Some(true);
            }
            if left.is_some_and(|r| r.contains(pointer)) {
                return Some(false);
            }
            return None;
        }
        if let (Some(left), Some(right)) = (left, right) {
            if right.contains(pointer) {
                return Some(true);
            }
            if left.contains(pointer) {
                return Some(false);
            }
            return None;
        }
        left.and_then(|rect| rect.contains(pointer).then_some(pointer.x >= rect.center().x))
    }

    /// Drop the closed documents, give the keyboard back to the
    /// inventory window that opened each, and show the neighbour of a
    /// selected document that left.
    fn reap_closed(&mut self, ctx: &egui::Context) {
        if !self.documents.iter().any(|e| e.closed) {
            return;
        }
        if self.single_window {
            // A closed selected tab hands its window to the
            // neighbour (the repair below would too, but the
            // focus/reveal belong to the switch).
            for wi in 0..self.windows.len() {
                let was = self.windows[wi].selected;
                if let Some(target) = was
                    && self.documents.iter().any(|e| e.target == target && e.closed)
                    && let Some(keep) = self.neighbor_in(wi, target)
                {
                    self.windows[wi].selected = Some(keep);
                    self.windows[wi].focus_selected = true;
                    self.windows[wi].tabs_state.reveal = true;
                    if let Some(e) = self.documents.iter_mut().find(|e| e.target == keep) {
                        e.tools.restore_scroll = true;
                    }
                }
            }
        } else if let Some(target) = self.separate_selected
            && let Some(index) = self.documents.iter().position(|e| e.target == target)
            && self.documents[index].closed
        {
            self.separate_selected = self.neighbor_of(index);
        }
        let closed: Vec<ScriptTarget> = self.documents.iter().filter(|e| e.closed).map(|e| e.target).collect();
        self.documents.retain(|e| {
            if e.closed
                && let Some(owner) = e.inventory_owner
            {
                crate::ui::inventory::return_focus_to(ctx, owner);
            }
            !e.closed
        });
        let windows_before = self.windows.len();
        if self.single_window {
            for w in &mut self.windows {
                w.tabs.retain(|t| !closed.contains(t));
                if let Some(split) = &mut w.split {
                    split.tabs.retain(|t| !closed.contains(t));
                }
            }
            // A window whose last tab closed goes away with it.
            let active_id = self.active_window_id();
            self.windows
                .retain(|w| !w.tabs.is_empty() || w.split.as_ref().is_some_and(|s| !s.tabs.is_empty()));
            self.repair_active_after_removal(active_id);
            for wi in 0..self.windows.len() {
                self.repair_split(wi);
            }
        }
        // A reaped window shifts every later window's index, and a
        // reaped document has no tab to carry: a drag in flight is
        // dropped instead of resolving against the window that slid
        // into its place.
        if self.windows.len() != windows_before || self.drag_tab.as_ref().is_some_and(|d| closed.contains(&d.target)) {
            self.drag_tab = None;
        }
        self.repair_selection();
    }

    /// One step of one window's close in progress: prompt its first
    /// unsaved tab (in that window's tab order), wait for a save
    /// already under way, or, when none is left, close the window
    /// over its clean tabs. A prompt already on show keeps its turn.
    fn advance_window_close(&mut self, wi: usize) {
        if wi >= self.windows.len() || !self.windows[wi].closing || self.documents.iter().any(|e| e.close_prompt && !e.closed) {
            return;
        }
        let keep = self.windows[wi].close_keep;
        let tabs = self.window_tabs(wi);
        let next = tabs.iter().copied().find(|t| {
            self.documents
                .iter()
                .any(|e| e.target == *t && !e.closed && Some(*t) != keep && (e.dirty() || e.saving.is_some()))
        });
        let Some(target) = next else {
            for e in &mut self.documents {
                if tabs.contains(&e.target) && Some(e.target) != keep {
                    e.closed = true;
                }
            }
            self.windows[wi].closing = false;
            self.windows[wi].close_keep = None;
            return;
        };
        let saving = self.documents.iter().any(|e| e.target == target && e.saving.is_some());
        // Only a real switch selects: while this tab's save is pending
        // advance runs every frame, and re-selecting it would request
        // the keyboard again and again.
        let shown = if self.in_right_pane(wi, target) {
            self.windows[wi].split.as_ref().is_some_and(|s| s.right == target)
        } else {
            self.windows[wi].selected == Some(target)
        };
        if !shown {
            self.select_tab(target);
        }
        if !saving {
            self.prompt_only(target);
        }
    }

    pub fn request_running(&mut self, target: ScriptTarget, running: bool) {
        if let Some(editor) = self.documents.iter_mut().find(|editor| editor.target == target) {
            editor.request_running(running);
        }
    }

    pub fn running_refused(&mut self, target: ScriptTarget, running: bool) {
        if let Some(editor) = self.documents.iter_mut().find(|editor| editor.target == target) {
            editor.running_refused(running);
        }
    }

    pub fn running_unavailable(&mut self, target: ScriptTarget, running: bool) {
        if let Some(editor) = self.documents.iter_mut().find(|editor| editor.target == target) {
            editor.running_unavailable(running);
        }
    }

    pub fn take_running_confirmation_retry(&mut self, target: ScriptTarget, running: bool) -> bool {
        self.documents
            .iter_mut()
            .find(|editor| editor.target == target)
            .is_some_and(|editor| {
                let expected = editor.requested_running.or(editor.recovery_in_flight);
                let retry = editor.running_confirmation_retry && expected.is_some_and(|expected| expected != running);
                if retry {
                    editor.running_confirmation_retry = false;
                }
                retry
            })
    }

    pub fn take_running_correction(&mut self, target: ScriptTarget) -> Option<bool> {
        self.documents
            .iter_mut()
            .find(|editor| editor.target == target)
            .and_then(|editor| editor.running_correction.take())
    }

    pub fn disconnected(&mut self) {
        // the latest text is copied, and the copies stay for the next login
        // whatever the editors do now (LLScriptEdContainer's destructor
        // keeps the file when there is no region)
        self.back_up_now(true);
        // Session output goes with the session: the next account must
        // not inherit this one's console history or its place in the
        // world buffer (draft recovery below is independent).
        self.console_lines.clear();
        self.console_seen = None;
        self.backups.release();
        self.includes.clear();
        self.history.set_scope(None);
        self.documents.retain(|e| e.dirty() || e.saving.is_some());
        self.drag_tab = None;
        for w in &mut self.windows {
            w.closing = false;
            w.close_keep = None;
            w.tabs.retain(|t| self.documents.iter().any(|e| e.target == *t));
            if let Some(split) = &mut w.split {
                split.tabs.retain(|t| self.documents.iter().any(|e| e.target == *t));
            }
        }
        let active_id = self.active_window_id();
        self.windows
            .retain(|w| !w.tabs.is_empty() || w.split.as_ref().is_some_and(|s| !s.tabs.is_empty()));
        self.repair_active_after_removal(active_id);
        for wi in 0..self.windows.len() {
            self.repair_split(wi);
        }
        self.repair_selection();
        for e in &mut self.documents {
            e.colors.cancel(&mut e.source);
            e.loading = None;
            e.experience.loading = None;
            e.saving = None;
            e.processing = None;
            e.tools.external = None;
            e.tools.external_starting = false;
            e.can_read = false;
            e.can_edit = false;
            e.can_reset = false;
            e.history_allowed = false;
            e.running = None;
            e.requested_running = None;
            e.running_confirmation_retry = false;
            e.resume_running = false;
            e.recovery_choice_explicit = false;
            e.compile_failure_stop_pending = false;
            e.recovery_in_flight = None;
            e.running_correction = None;
            e.close_prompt = false;
            e.close_after_save = false;
            e.fail(aurora_i18n::tr!("script-disconnected"));
        }
        // Pending rows go too, including the disconnect word just
        // queued above: the next session starts with a clean console.
        for e in &mut self.documents {
            e.output_pending.clear();
        }
    }

    pub fn prepare_exit(&mut self) -> bool {
        for e in &mut self.documents {
            e.colors.cancel(&mut e.source);
        }
        if self.documents.iter().any(|e| e.save_close_failed) {
            // A save a close was waiting on came back with compilation
            // errors: stop the close here as well as in show(), so no
            // frame ordering closes over it. show() takes the flag and
            // aborts the same way; a later, deliberate close of the
            // now-clean document still works.
            for w in &mut self.windows {
                w.closing = false;
                w.close_keep = None;
            }
            return false;
        }
        if !self.single_window {
            // Each window prompts its own unsaved script.
            let mut ready = true;
            for e in &mut self.documents {
                if !e.closed && (e.dirty() || e.saving.is_some()) {
                    e.close_prompt = true;
                    ready = false;
                }
            }
            return ready;
        }
        // One prompt at a time, on the first unsaved tab: the others
        // wait their turn behind the same Save / Discard / Cancel.
        let Some(target) = self
            .documents
            .iter()
            .find(|e| !e.closed && (e.dirty() || e.saving.is_some()))
            .map(|e| e.target)
        else {
            return true;
        };
        // The close operation carries itself from tab to tab (the
        // caller is one-shot: without this the viewer would stall on
        // the first prompt and need exiting again per tab).
        for w in &mut self.windows {
            w.closing = true;
            w.close_keep = None;
        }
        self.select_tab(target);
        self.prompt_only(target);
        false
    }

    /// A point on the strip over the source, for the demo pointer to rest
    /// on so captures show the panel faded under the pointer.
    pub fn demo_strip_point(&self) -> Option<egui::Pos2> {
        let rect = self.documents.get(self.demo_index()?)?.tools.source_rect?;
        Some(egui::pos2(rect.right() - 140.0, rect.top() + 17.0))
    }

    pub fn demo_edit(&mut self, target: ScriptTarget, source: String, save: bool) -> Option<Action> {
        let e = self.documents.iter_mut().find(|e| e.target == target)?;
        e.source = source;
        if save { e.save() } else { None }
    }

    /// AURORA_DEMO_EDITOR_SYNC: the script counts as sent to the external
    /// editor without launching one (the demo's editor is a socket client).
    pub fn demo_external(&mut self, target: ScriptTarget) {
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target && e.can_edit) {
            e.tools.external_starting = true;
        }
    }

    pub fn demo_experience(&mut self, target: ScriptTarget, experience: Uuid) -> Option<Action> {
        let e = self.documents.iter_mut().find(|e| e.target == target)?;
        e.experience.selected = Some(experience);
        e.save()
    }

    pub fn demo_indent(&mut self, target: ScriptTarget, ctx: &egui::Context, tabs: bool) {
        let Some(e) = self.documents.iter_mut().find(|e| e.target == target) else {
            return;
        };
        if tabs {
            e.source = e.source.replace("    ", "\t");
        }
        let Some(line) = e
            .source
            .find("llSay(")
            .and_then(|start| e.source[start..].find(';').map(|end| start + end + 1))
        else {
            return;
        };
        Self::focus_source(e, ctx, line);
    }

    pub fn demo_tabstops(&mut self, target: ScriptTarget, ctx: &egui::Context) {
        let Some(e) = self.documents.iter_mut().find(|e| e.target == target) else {
            return;
        };
        e.source = e.source.replacen("        llSay(", "       llSay(", 1);
        if let Some(position) = e.source.find("llSay(") {
            Self::focus_source(e, ctx, position);
        }
    }

    pub fn demo_close_brace(&mut self, target: ScriptTarget, ctx: &egui::Context, tabs: bool) {
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
            e.source = "default\n{\n    state_entry()\n    {\n        llSetColor(<0.2, 0.8, 1.0>, ALL_SIDES);\n        ".into();
            if tabs {
                e.source = e.source.replace("    ", "\t");
            }
            Self::focus_source(e, ctx, e.source.len());
        }
    }

    pub fn demo_color_events(&self, frame: u64, mode: &str) -> Vec<egui::Event> {
        use super::color_picker::Control;
        let Some(e) = self.demo_doc_ref() else { return Vec::new() };
        let rect = match frame {
            323 | 324 => e.colors.swatches.first().copied(),
            343 | 344 => e.colors.picker.controls.get(&Control::Slot(20)).copied(),
            363 | 364 if mode == "color-cancel" => e.colors.picker.controls.get(&Control::Cancel).copied(),
            363 | 364 if mode == "color-accept" => e.colors.picker.controls.get(&Control::Accept).copied(),
            _ => None,
        };
        let Some(rect) = rect else { return Vec::new() };
        let pos = rect.center();
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: frame % 2 == 1,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    pub fn demo_selection(&mut self, ctx: &egui::Context, outdent: bool) {
        if let Some(e) = self.demo_doc() {
            let Some(start) = e.source.find("integer count") else { return };
            let Some(end) = e.source.find("string greet") else { return };
            let id = format!("script_editor_{}_{}", e.target.object, e.target.item);
            let id = egui::Id::unique((&id, "source_text"));
            editing::select(ctx, id, e.source[..start].chars().count()..e.source[..end].chars().count(), true);
            if outdent {
                editing::selection_command(ctx, id, &mut e.source, editing::SelectionCommand::Indent);
            }
        }
    }

    pub fn demo_insertion_events(&mut self, ctx: &egui::Context, frame: u64, mode: &str) -> Vec<egui::Event> {
        let Some(e) = self.demo_doc() else { return Vec::new() };
        if mode == "hover-docs" {
            // The menu never opens here; hover accumulates from the first
            // frame, including through the loading overlay (nothing is
            // hovered until the editor shows).
            if let Some(rect) = e.tools.demo_hover_rect {
                return vec![egui::Event::PointerMoved(rect.center())];
            }
            return Vec::new();
        }
        // The menu opens itself for its screenshots (see insertion), so the
        // demo writes the filter directly: a synthetic Text event would land
        // wherever the keyboard happens to be.
        if frame == 860 && mode == "insert-filter" {
            e.tools.insert_filter = "color".into();
            return Vec::new();
        }
        if frame == 786 && mode == "insert-empty" {
            e.tools.insert_filter = "no_matching_function".into();
            return Vec::new();
        }
        if frame == 860 && mode == "insert-docs" {
            e.tools.insert_filter = "say".into();
            return Vec::new();
        }
        if frame == 870 && mode == "insert-docs" {
            // Rest the pointer on the first match so its docs popover opens
            // beside the menu.
            if let Some(row) = e.tools.insert_first_row {
                return vec![egui::Event::PointerMoved(row.center())];
            }
        }
        if frame == 910 && mode == "insert-filter" {
            let id = format!("script_editor_{}_{}", e.target.object, e.target.item);
            let id = egui::Id::unique((&id, "source_text")).with("insert_filter");
            if let Some(field) = ctx.read_response(id) {
                return vec![
                    egui::Event::PointerMoved(field.rect.center_bottom() + Vec2::new(0.0, 90.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: Vec2::new(0.0, -240.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    },
                ];
            }
        }
        Vec::new()
    }

    pub fn demo_folding_events(&self, frame: u64) -> Vec<egui::Event> {
        if !matches!(frame, 323 | 324) {
            return Vec::new();
        }
        let Some(e) = self.demo_doc_ref() else { return Vec::new() };
        let Some((_, rect)) = e.folding.controls.get(1) else {
            return Vec::new();
        };
        let pos = rect.center();
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: frame == 323,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    pub fn demo_tools(&mut self, target: ScriptTarget, ctx: &egui::Context, mode: &str, settings: &mut settings::ScriptSettings) {
        let Some(e) = self.documents.iter_mut().find(|e| e.target == target) else {
            return;
        };
        let id = format!("script_editor_{}_{}", target.object, target.item);
        let text_id = egui::Id::unique((&id, "source_text"));
        match mode {
            "search" | "search-left" | "search-inline" | "search-overlay" | "search-outside" => {
                settings.search_prefer_left = mode == "search-left";
                settings.search_inline = mode == "search-inline";
                let geometry = match mode {
                    "search-left" => Some((egui::pos2(450.0, 130.0), Vec2::new(660.0, 650.0))),
                    "search-inline" => Some((egui::pos2(170.0, 130.0), Vec2::new(800.0, 700.0))),
                    "search-overlay" => Some((egui::pos2(140.0, 130.0), Vec2::new(1300.0, 700.0))),
                    "search-outside" => Some((egui::pos2(-380.0, 130.0), Vec2::new(660.0, 650.0))),
                    _ => None,
                };
                if let Some((pos, size)) = geometry {
                    super::widgets::place_floater(ctx, WINDOW_ID, pos, size);
                }
                self.panels.search.begin(ctx, text_id, text_id, &e.source);
                self.panels.search.query = "llSay".into();
                self.panels.search.replacement = "llOwnerSay".into();
                self.panels.search.find(ctx, text_id, &e.source);
            }
            "completion" | "snippet" | "aids" => {
                super::widgets::place_floater(ctx, WINDOW_ID, egui::pos2(140.0, 110.0), egui::Vec2::new(1000.0, 780.0));
                match mode {
                    "completion" => {
                        e.source = e.source.replacen("\n        f\n", "\n        llSa\n", 1);
                        if let Some(at) = e.source.find("llSa\n") {
                            Self::focus_source(e, ctx, at + 4);
                        }
                    }
                    "snippet" => {
                        if let Some(at) = e.source.find("\n        f\n") {
                            Self::focus_source(e, ctx, at + 10);
                        }
                    }
                    _ => {
                        e.source = e
                            .source
                            .replacen("llSay(0, (string)count);", "llSay(0, \"touches: \" + (string)count);", 1);
                        if let Some(at) = e.source.find("llSay(0, \"touches:\"") {
                            // after the word `count`, just before its ')':
                            // occurrences and the bracket pair both show
                            let word = e.source[at..].find("count);").map(|w| at + w + 5);
                            Self::focus_source(e, ctx, word.unwrap_or(at + 6));
                        }
                    }
                }
            }
            "preferences" | "word-wrap-preferences" => {
                super::widgets::place_floater(ctx, WINDOW_ID, egui::pos2(140.0, 110.0), Vec2::new(1000.0, 780.0));
                self.panels.preferences.open = true;
            }
            "help" => {
                e.tools.help.open = true;
                e.tools.help.visit("llSay");
            }
            "preprocessor" | "processed" | "object-preprocessor" | "preprocessor-error" | "optimizations" => {
                if mode == "optimizations" {
                    super::widgets::place_floater(ctx, WINDOW_ID, egui::pos2(140.0, 110.0), Vec2::new(1100.0, 780.0));
                }
                settings.preprocessor = true;
                e.processor_settings.clone_from(settings);
                // The demo's passes go on this editor's snapshot only,
                // never on the shared settings every viewer reads.
                if mode == "optimizations" {
                    e.processor_settings.optimize_defaults = true;
                    e.processor_settings.optimize_casts = true;
                    e.processor_settings.optimize_const_globals = true;
                    e.processor_settings.optimize_short_names = true;
                    e.processor_settings.optimize_inline = true;
                    e.processor_settings.optimize_folding = true;
                    e.processor_settings.optimize_local_constants = true;
                    e.processor_settings.optimize_increments = true;
                    e.processor_settings.optimize_builtin_folds = true;
                }
                e.source = if mode == "preprocessor-error" {
                    "#if 1\n#error Demo preprocessing error\n#endif\n".into()
                } else if mode == "optimizations" {
                    "integer CHANNEL_VALUE_HERE = 42;\ninteger local_zero = 0;\ninteger tally_counter = 0;\nannounce_greeting(integer channel_to_use) { llSay(channel_to_use, \"Hello\"); }\nunused_helper() { llSay(0, \"never called\"); }\ndefault\n{\n    state_entry()\n    {\n        integer local_channel = 7;\n        announce_greeting((integer)CHANNEL_VALUE_HERE);\n        tally_counter = tally_counter + 1;\n        llSay(0, (string)(local_zero + (40 + 2)));\n        llSay(local_channel, (string)llStringLength(\"abcd\"));\n    }\n}\n".into()
                } else {
                    "#define CHANNEL 0\n#include \"library.lsl\"\nlist values = [1, 2];\ndefault\n{\n    state_entry()\n    {\n        values[1] = 42;\n        switch ((integer)values[1])\n        {\n            case 42: greet(CHANNEL); break;\n            default: llOwnerSay(\"Unexpected value\");\n        }\n    }\n}\n".into()
                };
                e.save();
            }
            "console" => {
                settings.preprocessor = true;
                super::widgets::place_floater(ctx, WINDOW_ID, egui::pos2(140.0, 110.0), egui::Vec2::new(1000.0, 780.0));
                super::widgets::expand_floater(ctx, WINDOW_ID);
                e.source = "default\n{\n    state_entry()\n    {\n        llOwnerSay(\"Hello from the demo script\");\n        llSay(0, \"not an error\")\n    }\n}\n".into();
                self.demo_console();
            }
            "optimizations-preferences" => {
                // Only the master switch: the page shows the profile's
                // own pass choices, so the capture stops mutating them.
                settings.preprocessor = true;
                super::widgets::place_floater(ctx, WINDOW_ID, egui::pos2(140.0, 110.0), Vec2::new(1000.0, 780.0));
                self.panels.preferences.open_optimizations();
            }
            _ => {}
        }
    }

    /// The aids demo's caret, placed again two frames after the move (the
    /// sizing pass after placing the window drops the first request).
    /// Places the caret just after `llSay` in the live-diagnostics demo
    /// script, inside `state_entry`, so captures show its breadcrumb path.
    pub fn demo_live_caret(&mut self, ctx: &egui::Context) {
        let Some(e) = self.demo_doc() else { return };
        if let Some(at) = e.source.find("llSay(PUBLIC_CHANNEL)") {
            let caret = e.source[..at + "llSay".len()].chars().count();
            let id = format!("script_editor_{}_{}", e.target.object, e.target.item);
            let id = egui::Id::unique((&id, "source_text"));
            editing::select(ctx, id, caret..caret, true);
        }
    }

    /// Places the caret inside the Lua demo script's touch handler,
    /// so its breadcrumb shows the enclosing function (the lua-tabs
    /// demo, run after the split is on screen).
    pub fn demo_lua_caret(&mut self, ctx: &egui::Context) {
        let Some(e) = self.documents.iter().find(|e| e.lua()) else {
            return;
        };
        if let Some(at) = e.source.find("ll.Say") {
            let caret = e.source[..at + "ll.Say".len()].chars().count();
            let id = egui::Id::unique((format!("script_editor_{}_{}", e.target.object, e.target.item), "source_text"));
            editing::select(ctx, id, caret..caret, true);
        }
    }

    /// Splits the active window: its first tab on the left, its second
    /// on the right (the split demo), in a wide window so the panes
    /// and their breadcrumbs read at a glance in captures.
    pub fn demo_split(&mut self, ctx: &egui::Context) {
        let wi = self.active_window.min(self.windows.len().saturating_sub(1));
        let Some(tabs) = self.windows.get(wi).map(|w| w.tabs.clone()) else {
            return;
        };
        if tabs.len() < 2 {
            return;
        }
        self.demo_wide_window(ctx);
        self.windows[wi].selected = Some(tabs[0]);
        self.load_into_right_pane(wi, tabs[1]);
    }

    /// Puts the shared editor window wide and tall for the large
    /// demo's captures (the `large` latency shape).
    pub fn demo_wide_window(&self, ctx: &egui::Context) {
        super::widgets::place_floater(ctx, WINDOW_ID, egui::pos2(140.0, 110.0), Vec2::new(1100.0, 780.0));
    }

    pub fn demo_aids_caret(&mut self, ctx: &egui::Context) {
        let Some(e) = self.demo_doc() else { return };
        if let Some(at) = e.source.find("(string)count") {
            let byte = at + "(string)count".len();
            let caret = e.source[..byte].chars().count();
            let id = format!("script_editor_{}_{}", e.target.object, e.target.item);
            let id = egui::Id::unique((&id, "source_text"));
            editing::select(ctx, id, caret..caret, true);
        }
    }

    /// Opens the output console on the leading demo script with a
    /// compile error of its own (the missing semicolon above it),
    /// a line it says to its owner and a run-time error of another
    /// object.
    pub fn demo_console(&mut self) {
        self.console_panel.open = true;
        let Some(e) = self.demo_doc_ref() else { return };
        let (target, name, object) = (e.target, e.name.clone(), e.target.object);
        let now = std::time::SystemTime::now();
        self.push_console(ConsoleEntry {
            time: now,
            from: name,
            text: "(5, 9) Syntax error: missing semicolon".into(),
            error: true,
            target: Some(target),
            line: Some(5),
            column: 9,
            processed: false,
            object,
        });
        let line = |at, from: &str, text: &str, kind, source| crate::world::ChatLine {
            time: at,
            from: from.into(),
            text: text.into(),
            kind,
            source,
            origin: crate::world::Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let mut lines = std::collections::VecDeque::new();
        lines.push_back((
            1,
            line(
                now + std::time::Duration::from_secs(1),
                "Demo object",
                "Hello from the demo script",
                crate::world::ChatKind::Object(aurora_net::ChatType::OwnerSay),
                object,
            ),
        ));
        lines.push_back((
            2,
            line(
                now + std::time::Duration::from_secs(2),
                "Unrelated door",
                "Script run-time error: MEMORY ALLOCATION FAILURE",
                crate::world::ChatKind::Object(aurora_net::ChatType::Debug),
                Uuid::from_u128(9_999),
            ),
        ));
        self.console_from(&lines);
    }

    pub fn demo_processed(&mut self, ctx: &egui::Context) {
        if let Some(e) = self.demo_doc() {
            e.tools.processed = true;
            let id = format!("script_editor_{}_{}", e.target.object, e.target.item);
            let id = egui::Id::unique((&id, "source_text")).with("processed");
            let at = e
                .tools
                .processed_source
                .find("\n//nfo_preprocessor_version 0\n")
                .map(|i| i + "\n//nfo_preprocessor_version 0\n".len())
                .unwrap_or(0);
            let at = e.tools.processed_source[..at].chars().count();
            editing::select(ctx, id, at..at, false);
            e.tools.scroll_to_cursor = true;
        }
    }

    fn focus_source(e: &Editor, ctx: &egui::Context, byte: usize) {
        let cursor = egui::text::CCursor::new(e.source[..byte].chars().count());
        let id = format!("script_editor_{}_{}", e.target.object, e.target.item);
        let text_id = egui::Id::unique((&id, "source_text"));
        if let Some(mut state) = egui::TextEdit::load_state(ctx, text_id) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
            state.store(ctx, text_id);
            ctx.memory_mut(|m| m.request_focus(text_id));
        }
    }

    pub fn demo_close_clean(&mut self, target: ScriptTarget) -> bool {
        let Some(index) = self
            .documents
            .iter()
            .position(|e| e.target == target && e.loaded && !e.dirty() && e.saving.is_none())
        else {
            return false;
        };
        if self.single_window {
            if let Some(wi) = self.window_of(target) {
                if self.in_right_pane(wi, target) {
                    if let Some(split) = self.windows[wi].split.as_mut() {
                        split.tabs.retain(|t| *t != target);
                    }
                } else {
                    if self.windows[wi].selected == Some(target) {
                        self.windows[wi].selected = self.neighbor_in(wi, target);
                    }
                    self.windows[wi].tabs.retain(|t| *t != target);
                }
                let empty = {
                    let w = &self.windows[wi];
                    w.tabs.is_empty() && w.split.as_ref().is_none_or(|s| s.tabs.is_empty())
                };
                if empty {
                    let active_id = self.active_window_id();
                    self.windows.remove(wi);
                    self.repair_active_after_removal(active_id);
                } else {
                    self.repair_window_selection(wi);
                    self.repair_split(wi);
                }
            }
        } else if self.separate_selected == Some(target) {
            self.separate_selected = self.neighbor_of(index);
        }
        self.documents.remove(index);
        true
    }

    /// Opens the editor of a script item, or raises it and shows its
    /// tab. A script already open is not loaded again and its caret is
    /// not moved: its tab is simply selected. `flags` are the item's:
    /// its language sets the target of a new editor only, so a
    /// reopened one keeps what was chosen and saved (`CompileTarget::for_item`).
    pub fn open(&mut self, target: ScriptTarget, name: String, can_read: bool, can_edit: bool, flags: u32) -> Option<Uuid> {
        for editor in &mut self.documents {
            editor.tools.focus_start = false;
        }
        if let Some(editor) = self.documents.iter_mut().find(|e| e.target == target) {
            editor.raise = true;
            editor.name = name;
            editor.can_read = can_read;
            editor.can_edit = can_edit;
            editor.can_reset = !target.object.is_nil();
            if self.single_window {
                self.select_tab(target);
            } else {
                // Its own window: raise it and focus its first
                // character, as a reopened window always did.
                editor.tools.focus_start = true;
            }
            return None;
        }
        let request = can_read.then(Uuid::new_v4);
        // The baseline epoch is read as the load starts: a clear landing
        // while the text loads then conservatively bars the seed, never
        // the other way round.
        let loading_clear_epoch = self
            .history
            .current_scope()
            .and_then(|scope| history::History::clear_epoch_of(&scope).ok().map(|epoch| (scope, epoch)));
        self.documents.push(Editor {
            target,
            inventory_owner: None,
            name,
            container: String::new(),
            container_folder: Uuid::nil(),
            source: String::new(),
            highlighter: syntax::Highlighter::default(),
            colors: colors::State::new(format!("script_color_picker_{}_{}", target.object, target.item)),
            folding: folding::State::default(),
            baseline: String::new(),
            loaded: false,
            loading: request,
            saving: None,
            can_read,
            can_edit,
            history_allowed: false,
            baseline_scope: None,
            baseline_clear_epoch: None,
            loading_clear_epoch,
            can_reset: !target.object.is_nil(),
            compile: CompileTarget::for_item(flags),
            baseline_compile: CompileTarget::for_item(flags),
            experience: experiences::State::default(),
            lua_scripts: false,
            running: None,
            requested_running: None,
            running_confirmation_retry: false,
            run_intent_revision: 0,
            resume_running: false,
            recovery_choice_explicit: false,
            compile_failure_stop_pending: false,
            recovery_in_flight: None,
            running_correction: None,
            status: if can_read {
                aurora_i18n::tr!("common-loading-2")
            } else {
                aurora_i18n::tr!("script-no-permission")
            }
            .into(),
            status_tone: if can_read { StatusTone::Plain } else { StatusTone::Bad },
            errors: Vec::new(),
            output_pending: Vec::new(),
            compile_failed: false,
            close_prompt: false,
            close_after_save: false,
            save_close_failed: false,
            closed: false,
            raise: true,
            tools: view::Tools::opening(),
            recompile_allowed: false,
            processor_settings: settings::ScriptSettings::default(),
            processor_environment: preprocessor::Environment::default(),
            processing: None,
        });
        if self.single_window {
            let wi = self.ensure_window();
            if !self.window_tabs(wi).contains(&target) {
                let w = &mut self.windows[wi];
                if w.split.as_ref().is_some_and(|s| s.right_active) {
                    w.split.as_mut().expect("checked above").tabs.push(target);
                } else {
                    w.tabs.push(target);
                }
            }
            self.select_tab(target);
        }
        request
    }

    pub fn loaded(&mut self, request: Uuid, target: ScriptTarget, result: Result<String, String>) {
        if let Some(include) = self.includes.remove(&request) {
            let _ = include.reply.send(result.map(|source| preprocessor::Include {
                source,
                asset: include.asset,
            }));
            return;
        }
        let Some(e) = self.documents.iter_mut().find(|e| e.target == target && e.loading == Some(request)) else {
            return;
        };
        e.loading = None;
        match result {
            Ok(source) => {
                e.tools.reset_history = true;
                e.tools.snippet = None;
                e.tools.popup = None;
                e.tools.processed_source.clone_from(&source);
                let source = preprocessor::decode(&source);
                e.tools.has_processed = source != e.tools.processed_source;
                e.tools.diagnostics_processed = false;
                e.baseline.clone_from(&source);
                // Apply the scope+epoch captured when this load started;
                // without one (no scope then), fall back to the current
                // scope with no epoch, which can never seed.
                match e.loading_clear_epoch.take() {
                    Some((scope, epoch)) => {
                        e.baseline_scope = Some(scope);
                        e.baseline_clear_epoch = Some(epoch);
                    }
                    None => {
                        e.baseline_scope = self.history.current_scope();
                        e.baseline_clear_epoch = None;
                    }
                }
                e.source = source;
                e.loaded = true;
                e.compile_failed = false;
                e.errors.clear();
                e.clear_status();
            }
            Err(reason) => {
                e.loading_clear_epoch = None;
                e.fail(reason);
            }
        }
    }

    /// Capture the scope+epoch for the load that is about to start (a
    /// Reload): a clear during the load then bars seeding conservatively,
    /// and never pairs one scope's epoch with another scope's baseline.
    pub fn begin_load_clear_epoch(&mut self, target: ScriptTarget) {
        let pair = self
            .history
            .current_scope()
            .and_then(|scope| history::History::clear_epoch_of(&scope).ok().map(|epoch| (scope, epoch)));
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
            e.loading_clear_epoch = pair;
        }
    }

    pub fn load_experiences(&mut self, target: ScriptTarget) -> Option<Action> {
        let e = self
            .documents
            .iter_mut()
            .find(|e| e.target == target && e.can_read && !target.object.is_nil())?;
        let request = e.experience.begin()?;
        Some(Action::Experiences { request, target })
    }

    pub fn include_asset(&mut self, request: Uuid, asset: Uuid) {
        if let Some(include) = self.includes.get_mut(&request) {
            include.asset = asset;
        }
    }

    pub fn experiences_loaded(&mut self, request: Uuid, target: ScriptTarget, result: aurora_net::scripts::experiences::ScriptExperiences) {
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
            e.experience.loaded(request, result);
        }
    }

    /// Adds one line to the output console, dropping the oldest when
    /// the store is full.
    fn push_console(&mut self, entry: ConsoleEntry) {
        if self.console_lines.len() == CONSOLE_MAX {
            self.console_lines.pop_front();
        }
        self.console_lines.push_back(entry);
    }

    /// Feeds the console from the world's kept script lines since the
    /// last call: what objects said to their owner and their run-time
    /// errors, whoever owns the object. A line from an open script's
    /// object names that script, so clicking it shows the script.
    /// Called once a frame by the app, before the editors draw.
    pub fn console_from(&mut self, lines: &std::collections::VecDeque<(u64, crate::world::ChatLine)>) {
        for (seq, line) in lines {
            if self.console_seen.is_some_and(|seen| *seq <= seen) {
                continue;
            }
            self.console_seen = Some(*seq);
            // A world line names only its object, not a script: it
            // is not navigable (the first open script of that object
            // need not be the one that spoke).
            self.push_console(ConsoleEntry {
                time: line.time,
                from: line.from.clone(),
                text: line.text.clone(),
                error: matches!(line.kind, crate::world::ChatKind::Object(aurora_net::ChatType::Debug)),
                target: None,
                line: None,
                column: 0,
                processed: false,
                object: line.source,
            });
        }
    }

    pub fn saved(&mut self, request: Uuid, target: ScriptTarget, result: &Result<ScriptSaved, String>) -> bool {
        self.saved_with_history(request, target, result, None)
    }

    pub fn set_history_scope(&mut self, scope: Option<HistoryScope>) {
        self.history.set_scope(scope);
    }

    /// Whether a history clear is queued or running: at exit it gets a
    /// longer drain than ordinary appends, because the user explicitly
    /// asked for those revisions to be gone.
    pub fn history_clear_pending(&self) -> bool {
        self.history.has_pending_clear()
    }

    /// Drain queued history writes at exit and collect their outcomes.
    pub fn flush_history_before_exit(&mut self, ctx: &egui::Context, limit: std::time::Duration) -> bool {
        self.history.finish_writes(ctx, limit)
    }

    pub fn request_clear_history(&mut self) {
        self.history.request_clear();
    }

    pub fn open_history(&mut self, ctx: &egui::Context, target: ScriptTarget) {
        self.history.open(ctx, target);
    }

    pub fn show_history(&mut self, ctx: &egui::Context, p: &Palette, settings: &settings::ScriptSettings, demo_capture: bool) -> bool {
        let shown = self.history.show(ctx, p, &mut self.documents, settings, demo_capture);
        // A revision was just restored into a document that may sit in a
        // hidden tab: select it (and raise its window) before the focus
        // request `restore` already queued for its source text.
        if let Some(target) = self.history.restored_target.take() {
            self.select_tab(target);
        }
        shown
    }

    /// Take the pending once-per-session no-wallet notice (a write
    /// failed because the vault key is unavailable).
    pub fn take_history_key_notice(&mut self) -> bool {
        self.history.take_key_notice()
    }

    pub fn saved_with_history(
        &mut self,
        request: Uuid,
        target: ScriptTarget,
        result: &Result<ScriptSaved, String>,
        capture: Option<(&egui::Context, HistoryScope, usize)>,
    ) -> bool {
        // A window close in progress may be waiting on this save (the
        // window's own close button, not only the exit prompt): computed
        // before the document is borrowed below.
        let close_waiting = self.window_of(target).is_some_and(|wi| self.windows[wi].closing);
        let Some(e) = self
            .documents
            .iter_mut()
            .find(|e| e.target == target && e.saving.as_ref().is_some_and(|s| s.request == request))
        else {
            return false;
        };
        let Some(pending) = e.saving.take() else { return false };
        // finishedLSLUpload / failedLSLUpload: the result goes to the
        // editor that follows the script
        if (e.tools.external.is_some() || e.tools.external_starting) && self.compiled.len() < MAX_COMPILED {
            let lua = pending.compile == CompileTarget::Luau;
            self.compiled.push(match result {
                Ok(saved) => Compiled {
                    target,
                    compiled: saved.compiled,
                    running: !target.object.is_nil() && pending.running,
                    errors: saved.errors.clone(),
                    lua,
                },
                Err(reason) => Compiled {
                    target,
                    compiled: false,
                    running: false,
                    errors: vec![aurora_i18n::tr!("script-sync-upload-failed", reason = reason.as_str())],
                    lua,
                },
            });
        }
        match result {
            Ok(saved) => {
                // An authorised acknowledgement is archived for the scope it
                // was saved under, whatever scope the baseline came from (a
                // retained editor after a reconnect); the baseline seeds the
                // history only when it belongs to that same scope.
                let baseline_scope = match &capture {
                    Some((_, scope, _)) => Some(scope.clone()),
                    None => self.history.current_scope(),
                };
                if let Some((ctx, scope, limit)) = capture {
                    // Seed only from this scope's own baseline when the
                    // clear epoch has not moved on since it was set: the
                    // epoch travels to the writer, which rechecks it under
                    // the account lock, so a clear racing this append
                    // still wins. Ordinary saves of other scripts do not
                    // affect this baseline.
                    let seed_epoch = (e.baseline_scope.as_ref() == Some(&scope))
                        .then_some(e.baseline_clear_epoch)
                        .flatten();
                    self.history
                        .record(history::Capture { ctx, scope, limit }, e, &pending, saved, seed_epoch);
                }
                e.baseline = pending.source;
                e.baseline_clear_epoch = match &pending.clear_epoch {
                    Some((epoch_scope, epoch)) if baseline_scope.as_ref() == Some(epoch_scope) => Some(*epoch),
                    _ => None,
                };
                e.baseline_scope = baseline_scope;
                e.baseline_compile = pending.compile;
                e.experience.baseline = pending.experience;
                e.compile_failed = !saved.compiled;
                if saved.compiled {
                    e.resume_running = false;
                    e.recovery_choice_explicit = false;
                    e.compile_failure_stop_pending = false;
                    e.recovery_in_flight = None;
                    if pending.recovery && e.run_intent_revision == pending.run_intent_revision {
                        e.recovery_in_flight = Some(pending.running);
                        e.running_confirmation_retry = true;
                    }
                    if e.run_intent_revision != pending.run_intent_revision {
                        e.recovery_in_flight = None;
                        let requested = e.requested_running.unwrap_or(e.running.unwrap_or(pending.running));
                        if requested != pending.running && !target.object.is_nil() {
                            e.requested_running = Some(requested);
                            e.running_confirmation_retry = true;
                            e.running_correction = Some(requested);
                        }
                    }
                } else {
                    e.compile_failure_stop_pending = true;
                    e.recovery_in_flight = None;
                    if !e.recovery_choice_explicit {
                        e.resume_running = if e.run_intent_revision == pending.run_intent_revision {
                            pending.running
                        } else {
                            e.requested_running.unwrap_or(e.running.unwrap_or(pending.running))
                        };
                    }
                }
                // #5064: the lines of a preprocessed upload are the
                // preprocessor's; an error is told where it is in the script
                // once, here, not on every frame
                (e.errors, e.tools.error_in_source) = if e.tools.diagnostics_processed {
                    saved
                        .errors
                        .iter()
                        .map(|error| preprocessor::map_error(error, &e.tools.origins))
                        .unzip()
                } else {
                    (saved.errors.clone(), Vec::new())
                };
                // Each compile error is also a line of the console,
                // naming its source line when it leads with one.
                for (index, text) in e.errors.iter().enumerate() {
                    // The row's location is in the preprocessed text
                    // when the error was not mapped back to the source.
                    let processed = e.tools.diagnostics_processed && !e.tools.error_in_source.get(index).copied().unwrap_or(false);
                    let column = editing::error_location(text).map_or(0, |(_, column)| column);
                    e.output_pending.push((
                        std::time::SystemTime::now(),
                        text.clone(),
                        true,
                        error_line_of(text),
                        column,
                        processed,
                    ));
                }
                if !saved.compiled {
                    e.fail(aurora_i18n::tr!("script-saved-compile-failed"));
                } else if saved.checked {
                    e.good(aurora_i18n::tr!("script-saved"));
                } else {
                    e.good(aurora_i18n::tr!("script-saved-not-compiled"));
                }
                if e.close_after_save && saved.compiled && !e.dirty() {
                    e.closed = true;
                } else if (e.close_after_save || e.close_prompt || close_waiting) && !saved.compiled {
                    // The save that should have closed this tab did not:
                    // it stays open with its error over its source.
                    e.save_close_failed = true;
                }
            }
            Err(reason) => {
                if e.close_after_save || close_waiting {
                    e.save_close_failed = true;
                }
                e.fail(reason.clone());
            }
        }
        e.close_after_save = false;
        true
    }

    pub fn running(&mut self, target: ScriptTarget, running: bool, compile: Option<CompileTarget>) {
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target) {
            let save_pending = e.saving.is_some();
            let live_request_pending = e.requested_running.is_some();
            // LLLiveLSLEditor::processScriptRunningReply: the first reply
            // names the VM. A Lua source (its item subtype, which set Luau
            // when the editor opened) stays Lua whatever the reply says:
            // saved as LSL it would fail or break.
            if e.running.is_none()
                && e.baseline_compile != CompileTarget::Luau
                && let Some(compile) = compile
            {
                e.compile = compile;
                e.baseline_compile = compile;
            }
            if !save_pending {
                let request_confirmed = e.requested_running.is_some_and(|requested| requested == running);
                let recovery_confirmed = e.recovery_in_flight.is_some_and(|requested| requested == running);
                let live_confirmation_exhausted = live_request_pending && !e.running_confirmation_retry && !request_confirmed;
                let recovery_confirmation_exhausted =
                    !live_request_pending && e.recovery_in_flight.is_some() && !e.running_confirmation_retry;
                if (!live_request_pending && e.recovery_in_flight.is_none())
                    || request_confirmed
                    || recovery_confirmed
                    || live_confirmation_exhausted
                    || recovery_confirmation_exhausted
                {
                    e.requested_running = None;
                    e.recovery_in_flight = None;
                    e.running_confirmation_retry = false;
                }
            }
            if e.compile_failed && !e.recovery_choice_explicit && e.requested_running.is_none() {
                // ScriptRunningReply has no request id, so an old Running
                // reply cannot supersede the recovery choice reliably.
                if !e.compile_failure_stop_pending {
                    e.resume_running = running;
                }
            }
            e.running = Some(running);
        }
    }

    pub fn color_picker(&mut self) -> Option<&mut super::color_picker::ColorPicker> {
        let index = self
            .documents
            .iter()
            .position(|e| e.colors.picker.pipette)
            .or_else(|| self.documents.iter().position(|e| e.colors.picker.is_open()))?;
        Some(&mut self.documents[index].colors.picker)
    }

    pub fn color_pipette(&self) -> bool {
        self.documents.iter().any(|e| e.colors.picker.pipette)
    }

    pub fn color_open(&self) -> bool {
        self.documents.iter().any(|e| e.colors.picker.is_open())
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        settings: &mut settings::ScriptSettings,
        color_prefs: &mut super::color_picker::Preferences,
    ) -> Vec<Action> {
        let colors_before = color_prefs.clone();
        let mut actions = Vec::new();
        if self.panels.preferences.show(ctx, p, settings) {
            actions.push(Action::SettingsChanged);
        }
        if settings.single_window != self.single_window {
            // The mode changed under the open editors (the status bar
            // toggle or the preferences): a close operation of the
            // other mode does not carry over.
            self.single_window = settings.single_window;
            if self.single_window {
                // Collapse into the one shared window, in documents
                // order. Coming back, the kept selection may sit past
                // the bar's right edge at scroll zero: reveal it
                // (without the keyboard grab a tab switch takes —
                // toggling the mode must not steal it).
                let mut w = EditorWindow::new(WINDOW_ID.into());
                w.tabs = self.documents.iter().filter(|e| !e.closed).map(|e| e.target).collect();
                w.selected = self
                    .separate_selected
                    .filter(|t| w.tabs.contains(t))
                    .or_else(|| w.tabs.first().copied());
                w.tabs_state.reveal = true;
                self.windows = vec![w];
                self.active_window = 0;
            } else {
                // The active window's active pane is kept as the way
                // back into single-window mode (a split dissolves with
                // the windows); with separate windows it has no meaning.
                self.separate_selected = self
                    .windows
                    .get(self.active_window)
                    .and_then(|w| match &w.split {
                        Some(split) if split.right_active => Some(split.right),
                        _ => w.selected,
                    })
                    .or_else(|| self.windows.first().and_then(|w| w.selected))
                    .or_else(|| self.documents.iter().find(|e| !e.closed).map(|e| e.target));
                self.windows.clear();
                self.active_window = 0;
            }
            for e in &mut self.documents {
                e.close_prompt = false;
            }
            // The window list was rebuilt: a drag's source index is stale.
            self.drag_tab = None;
        }
        // The editors' own words join the console store first, each
        // with its script as its target: a document closed-and-saved
        // last frame queues its outcome and marks itself closed, and
        // reaping it before this drain would discard that message.
        {
            let mut drained: Vec<ConsoleEntry> = Vec::new();
            for e in &mut self.documents {
                for (time, text, error, line, column, processed) in std::mem::take(&mut e.output_pending) {
                    drained.push(ConsoleEntry {
                        time,
                        from: e.name.clone(),
                        text,
                        error,
                        target: Some(e.target),
                        line,
                        column,
                        processed,
                        object: e.target.object,
                    });
                }
            }
            for entry in drained {
                self.push_console(entry);
            }
        }
        self.reap_closed(ctx);
        self.repair_selection();
        let mut raised: Vec<ScriptTarget> = Vec::new();
        let mut close_failed = false;
        for e in &mut self.documents {
            if e.closed {
                continue;
            }
            e.recompile_allowed = settings.preprocessor && settings.recompile;
            if e.processor_settings != *settings {
                e.processor_settings.clone_from(settings);
            }
            e.processor_environment.agent = self.agent;
            e.lua_scripts = self.lua_scripts;
            if e.processor_environment.agent_name != self.agent_name {
                e.processor_environment.agent_name.clone_from(&self.agent_name);
            }
            if let Some(job) = e.processing.as_ref() {
                for request in job.includes.try_iter() {
                    self.includes.insert(
                        request.id,
                        PendingInclude {
                            owner: e.target,
                            asset: Uuid::nil(),
                            reply: request.reply,
                        },
                    );
                    actions.push(Action::Include {
                        request: request.id,
                        name: request.name,
                    });
                }
            }
            if let Some(result) = e.processing.as_ref().and_then(|job| job.done.try_recv().ok()) {
                e.processing = None;
                self.includes.retain(|_, include| include.owner != e.target);
                match result {
                    Ok(output) => {
                        e.tools.has_processed = true;
                        e.tools.diagnostics_processed = true;
                        e.tools.processed_source = output.uploaded.clone();
                        e.tools.origins = output.origins;
                        // LLPreviewLSL::saveIfNeeded: //mono and //lsl2 only choose between the LSL VMs
                        if let Some(mono) = output.mono
                            && matches!(e.compile, CompileTarget::Mono | CompileTarget::Lsl2)
                        {
                            e.compile = if mono { CompileTarget::Mono } else { CompileTarget::Lsl2 };
                            if let Some(pending) = e.saving.as_mut() {
                                pending.compile = e.compile;
                            }
                        }
                        e.errors = output.warnings;
                        if let Some(pending) = e.saving.as_mut() {
                            let running = if e.run_intent_revision == pending.run_intent_revision {
                                pending.running
                            } else {
                                e.requested_running.unwrap_or(e.running.unwrap_or(pending.running))
                            };
                            pending.running = running;
                            actions.push(Action::Save {
                                request: pending.request,
                                target: e.target,
                                options: ScriptOptions {
                                    compile: pending.compile,
                                    running,
                                    experience: pending.experience.unwrap_or_default(),
                                },
                                source: output.uploaded,
                            });
                        }
                    }
                    Err(reason) => {
                        let pending = e.saving.take();
                        // A window close in progress may be waiting on
                        // this save (advance_window_close waits out
                        // `saving` without setting close_after_save):
                        // stop it here too, as saved_with_history does
                        // for upload failures.
                        let close_waiting = self.windows.iter().any(|w| {
                            w.closing && (w.tabs.contains(&e.target) || w.split.as_ref().is_some_and(|s| s.tabs.contains(&e.target)))
                        });
                        if e.close_after_save || close_waiting {
                            close_failed = true;
                        }
                        if let Some(pending) = pending
                            && !e.recovery_choice_explicit
                            && !e.compile_failure_stop_pending
                        {
                            e.resume_running = e.requested_running.or(e.running).unwrap_or(pending.running);
                        }
                        e.close_after_save = false;
                        e.compile_failed = true;
                        e.errors = vec![reason];
                        e.fail(aurora_i18n::tr!("script-preproc-failed"));
                    }
                }
            }
            if std::mem::take(&mut e.save_close_failed) {
                close_failed = true;
            }
            if std::mem::take(&mut e.raise) {
                raised.push(e.target);
            }
        }
        if close_failed {
            // A save that should have closed its tab failed: the tab
            // stays open with its error, and a window close in
            // progress stops there instead of closing over it.
            for w in &mut self.windows {
                w.closing = false;
                w.close_keep = None;
            }
        }
        if self.single_window {
            for wi in 0..self.windows.len() {
                if self.windows[wi].selected.is_some_and(|t| raised.contains(&t))
                    || self.windows[wi].split.as_ref().is_some_and(|s| raised.contains(&s.right))
                {
                    super::widgets::expand_floater(ctx, &self.windows[wi].id.clone());
                }
                self.advance_window_close(wi);
            }
            // File jobs and external-editor watches keep running for the
            // documents in the background; their results land on their own
            // document without taking the keyboard, and a conflict waits
            // for its tab to be shown. (With separate windows every
            // document renders and polls its own below.)
            for e in &mut self.documents {
                let shown = self.windows.iter().any(|w| w.selected == Some(e.target));
                if e.closed || shown || (e.tools.file_job.is_none() && e.tools.external.is_none()) {
                    continue;
                }
                let key = format!("script_editor_{}_{}", e.target.object, e.target.item);
                let id = egui::Id::unique((&key, "source_text"));
                view::poll_files(ctx, e, id, settings, &mut actions);
            }
        }
        if self.single_window {
            // Tabbed windows: in each, only its selected document
            // renders, under its tab bar. The others keep their loads,
            // saves, preprocessing and file jobs running above, and their
            // replies still land on them without taking the keyboard.
            self.repair_selection();
            for wi in 0..self.windows.len() {
                self.repair_split(wi);
                // A press that started in the other pane's source makes
                // it active this frame, not the next: the header,
                // console and status bar below then belong to the pane
                // being clicked from the first paint, instead of
                // swapping a frame later (the flicker on pane switch).
                // The rects are last frame's, which is where the press
                // on screen still is.
                let mut pressed_pane: Option<bool> = None;
                // Only a press that started this frame, on this window
                // as the topmost at that point, may flip the pane: a
                // held press keeps its origin for frames, and a covered
                // window's cached rects must not react to a click that
                // landed on the window above it — any window, not only
                // another editor (the topmost layer at the origin is
                // egui's own answer, as in `build::tool_floaters`).
                let press_started = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
                if press_started && self.windows[wi].split.is_some() {
                    let (left_rect, right_rect) = self.pane_rects(wi);
                    if let Some(origin) = ctx.input(|i| i.pointer.press_origin())
                        && ctx
                            .layer_id_at(origin)
                            .is_some_and(|layer| layer.id == egui::Id::unique(&self.windows[wi].id))
                    {
                        let to_right = right_rect.is_some_and(|r| r.contains(origin));
                        let to_left = left_rect.is_some_and(|r| r.contains(origin));
                        if to_right != to_left {
                            pressed_pane = Some(to_right);
                            let mut flipped = false;
                            if let Some(split) = self.windows[wi].split.as_mut()
                                && split.right_active != to_right
                            {
                                split.right_active = to_right;
                                flipped = true;
                            }
                            if flipped && press_started {
                                // The keyboard follows a press that *started* in
                                // the other pane: clicking its minimap or
                                // scrollbar does not focus its text field, so
                                // without this the focus tracking below flips
                                // the pane straight back on release (the flicker
                                // when using the other pane's minimap rail).
                                // Later held frames do not steal focus: a divider
                                // drag moves the pane edge under the stationary
                                // press origin, which is not a press in that pane.
                                self.windows[wi].focus_selected = true;
                            }
                        }
                    }
                }
                let Some(left_index) = self.windows[wi]
                    .selected
                    .and_then(|t| self.documents.iter().position(|e| e.target == t && !e.closed))
                else {
                    continue;
                };
                // With a split, the active pane's document drives the
                // header, tabs, console and status bar; the other pane
                // is drawn beside it from its own document.
                let right_index = self.windows[wi]
                    .split
                    .as_ref()
                    .and_then(|s| self.documents.iter().position(|e| e.target == s.right && !e.closed))
                    .filter(|&ri| ri != left_index);
                let right_active = right_index.is_some() && self.windows[wi].split.as_ref().is_some_and(|s| s.right_active);
                let (index, other_index) = if right_active {
                    (right_index.expect("checked above"), Some(left_index))
                } else {
                    (left_index, right_index)
                };
                let other_source_id = other_index.map(|oi| {
                    let t = &self.documents[oi].target;
                    egui::Id::unique((format!("script_editor_{}_{}", t.object, t.item), "source_text"))
                });
                let target = self.documents[index].target;
                let key = format!("script_editor_{}_{}", target.object, target.item);
                let source_id = egui::Id::unique((&key, "source_text"));
                // The keyboard goes to this source, caret unmoved — unless
                // Find already owns it on this document.
                if std::mem::take(&mut self.windows[wi].focus_selected) && !self.panels.search.owns(source_id) {
                    let visible = if self.documents[index].tools.processed {
                        source_id.with("processed")
                    } else {
                        source_id
                    };
                    ctx.memory_mut(|m| m.request_focus(visible));
                }
                let (title, rename_name, can_rename) = {
                    let e = &self.documents[index];
                    (
                        format!("{}{}", e.name, if e.dirty() { " *" } else { "" }),
                        e.name.clone(),
                        e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none(),
                    )
                };
                focus::claim(
                    ctx,
                    egui::LayerId::new(egui::Order::Middle, egui::Id::unique(self.windows[wi].id.clone())),
                    source_id,
                );
                // Working in a window (not only switching its tab) makes
                // it the active one, for where the next tab opens; and
                // focus in a pane makes that pane the active one —
                // unless this frame's press already chose (its focus
                // lands during the drawing below, so the stale focus
                // read here would flip it straight back).
                let focused = |t: Option<ScriptTarget>| {
                    t.is_some_and(|t| {
                        let id = egui::Id::unique((format!("script_editor_{}_{}", t.object, t.item), "source_text"));
                        ctx.memory(|m| m.has_focus(id) || m.has_focus(id.with("processed")))
                    })
                };
                let left_focused = focused(self.windows[wi].selected);
                let right_focused = focused(self.windows[wi].split.as_ref().map(|s| s.right));
                if left_focused || right_focused {
                    self.active_window = wi;
                }
                if pressed_pane.is_none()
                    && left_focused != right_focused
                    && let Some(split) = self.windows[wi].split.as_mut()
                {
                    split.right_active = right_focused;
                }
                self.refresh_tab_infos(wi);
                let mut open = true;
                let mut tab_pick = None;
                let mut console_pick = None;
                {
                    let documents = &mut self.documents;
                    let panels = &mut self.panels;
                    let console_panel = &mut self.console_panel;
                    let console_lines = &self.console_lines;
                    let drag_tab = &mut self.drag_tab;
                    let win = &mut self.windows[wi];
                    let tabs = &win.tab_infos;
                    let selected = &win.selected;
                    let tabs_state = &mut win.tabs_state;
                    let split = &mut win.split;
                    let docs: &mut [Editor] = documents;
                    let (active_e, other_e): (&mut Editor, Option<&mut Editor>) = match other_index {
                        Some(oi) if oi < index => {
                            let (l, r) = docs.split_at_mut(index);
                            (&mut r[0], Some(&mut l[oi]))
                        }
                        Some(oi) => {
                            let (l, r) = docs.split_at_mut(oi);
                            (&mut l[index], Some(&mut r[0]))
                        }
                        None => (&mut docs[index], None),
                    };
                    Floater::new(
                        &win.id,
                        title,
                        ctx.content_rect().center() - Vec2::new(330.0, 260.0),
                        Vec2::new(660.0, 520.0),
                    )
                    .cascade(super::widgets::CascadeGroup::Script)
                    .allow_partial_outside()
                    .rename_title(rename_name, can_rename)
                    .show(ctx, p, &mut open, |ui| {
                        let (tab, console) = view::body(
                            ui,
                            p,
                            active_e,
                            source_id,
                            other_e,
                            other_source_id,
                            split.as_mut(),
                            settings,
                            panels,
                            &mut actions,
                            tabs,
                            selected,
                            tabs_state,
                            drag_tab,
                            wi,
                            console_panel,
                            console_lines,
                        );
                        tab_pick = tab;
                        console_pick = console;
                    });
                }
                if let Some(name) = super::widgets::take_title_rename(ctx, &self.windows[wi].id.clone()) {
                    let e = &self.documents[index];
                    if e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none() && name != e.name {
                        actions.push(Action::Rename { target, name });
                    }
                }
                match tab_pick {
                    Some(view::TabPick::Select(picked, right_pane)) => {
                        // A click loads into the pane whose bar was clicked.
                        if right_pane {
                            self.load_into_right_pane(wi, picked);
                        } else if self.windows[wi].split.is_some() {
                            self.load_into_left_pane(wi, picked);
                        } else {
                            self.select_tab(picked);
                        }
                    }
                    Some(view::TabPick::Close(picked)) => self.request_close(picked),
                    Some(view::TabPick::CloseOthers(picked)) => self.request_close_others(picked),
                    Some(view::TabPick::CloseAll) => self.request_close_all(wi),
                    Some(view::TabPick::Detach(picked)) => self.detach_tab(ctx, picked, None),
                    Some(view::TabPick::SplitRight(picked)) => self.load_into_right_pane(wi, picked),
                    None => {}
                }
                if std::mem::take(&mut self.documents[index].tools.container_pick) {
                    if !target.object.is_nil() {
                        actions.push(Action::SelectObject(target.object));
                    } else if !self.documents[index].container_folder.is_nil() {
                        actions.push(Action::OpenFolder(self.documents[index].container_folder));
                    }
                }
                self.apply_console_pick(ctx, console_pick);
                if !open {
                    // The window's close cross: its unsaved tabs are asked
                    // in turn (advance_window_close), clean ones close
                    // with the window, and Cancel stops the operation.
                    let e = &mut self.documents[index];
                    e.colors.cancel(&mut e.source);
                    self.windows[wi].closing = true;
                    self.windows[wi].close_keep = None;
                    self.advance_window_close(wi);
                }
                // The window's selected document's own dialogs and colour
                // picker: the prompt below belongs to whichever tab asked.
                if let Some(index) = self.windows[wi]
                    .selected
                    .and_then(|t| self.documents.iter().position(|e| e.target == t && !e.closed))
                {
                    let target = self.documents[index].target;
                    let key = format!("script_editor_{}_{}", target.object, target.item);
                    let sid = egui::Id::unique((&key, "source_text"));
                    let documents = &mut self.documents;
                    let panels = &mut self.panels;
                    let e = &mut documents[index];
                    if !e.closed {
                        view::dialogs(ctx, p, e, sid, settings, panels, &mut actions);
                        if let Some(literal) = e.colors.clicked.take() {
                            e.colors
                                .open(&mut e.source, ctx, sid, egui::Id::unique(self.windows[wi].id.clone()), literal);
                        }
                        e.colors.show(
                            ctx,
                            p,
                            color_prefs,
                            &mut e.source,
                            e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none() && !e.tools.processed,
                        );
                    }
                }
                // The right pane's document gets its dialogs too: a
                // context-menu command crumb (Cut, Select all, ...)
                // or a colour click there posts under its own id,
                // which nobody consumed while only the selected
                // document's dialogs ran.
                if let Some(right_target) = self.windows[wi].split.as_ref().map(|s| s.right)
                    && let Some(index) = self.documents.iter().position(|e| e.target == right_target && !e.closed)
                {
                    let key = format!("script_editor_{}_{}", right_target.object, right_target.item);
                    let sid = egui::Id::unique((&key, "source_text"));
                    let documents = &mut self.documents;
                    let panels = &mut self.panels;
                    let e = &mut documents[index];
                    if !e.closed {
                        view::dialogs(ctx, p, e, sid, settings, panels, &mut actions);
                        if let Some(literal) = e.colors.clicked.take() {
                            e.colors
                                .open(&mut e.source, ctx, sid, egui::Id::unique(self.windows[wi].id.clone()), literal);
                        }
                        e.colors.show(
                            ctx,
                            p,
                            color_prefs,
                            &mut e.source,
                            e.can_edit && e.loaded && e.saving.is_none() && !e.loading.is_none() && !e.tools.processed,
                        );
                    }
                }
            }
            self.resolve_tab_drop(ctx);
            // Torn out and over no bar (over the desktop): the
            // carried tab still follows the pointer, on a
            // foreground layer (a bar's own preview covers the
            // pointer being over a bar).
            // A drag begun outside the viewer paints its carried
            // tab in its own bar (see `document_tabs`): this pass
            // and its pointer are the viewer's, in other points.
            if let Some(d) = self
                .drag_tab
                .as_ref()
                .filter(|d| d.torn_off && d.viewport == egui::ViewportId::ROOT)
            {
                let over_any_bar = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|pointer| {
                    self.windows
                        .iter()
                        .any(|w| w.tabs_state.bar_rect.is_some_and(|r| r.contains(pointer)))
                });
                if !over_any_bar {
                    let panel_fill = settings.color(settings::ColorRole::Background, p);
                    let targets: Vec<(Option<egui::Rect>, Option<egui::Rect>)> =
                        (0..self.windows.len()).map(|wi| self.pane_rects(wi)).collect();
                    view::paint_tab_drag_preview(ctx, p, d, panel_fill, &targets);
                }
            }
            // The unsaved-changes prompt: one tab at a time. Cancel stops
            // the close operation everywhere: prepare_exit (and Close
            // others) arms every window, so clearing only the prompted
            // window would let the others close over their clean tabs.
            let mut stop_close = false;
            let mut prompt_window: Option<usize> = None;
            if let Some(index) = self.documents.iter().position(|e| e.close_prompt && !e.closed) {
                let target = self.documents[index].target;
                prompt_window = self.window_of(target);
                let floater_id = prompt_window
                    .map(|wi| format!("{}_close", self.windows[wi].id))
                    .unwrap_or_else(|| format!("{WINDOW_ID}_close"));
                stop_close = Self::close_prompt_dialog(ctx, p, &mut self.documents[index], &mut actions, &floater_id);
            }
            if stop_close {
                let keep = prompt_window.and_then(|wi| self.windows[wi].close_keep.take());
                for w in &mut self.windows {
                    w.closing = false;
                    w.close_keep = None;
                }
                if let Some(keep) = keep {
                    self.select_tab(keep);
                }
            }
            self.reap_closed(ctx);
            for wi in 0..self.windows.len() {
                self.advance_window_close(wi);
            }
            self.reap_closed(ctx);
        } else {
            // Separate windows, the way it was before tabs: each script
            // in its own window, prompted by its own close cross.
            for index in 0..self.documents.len() {
                if self.documents[index].closed {
                    continue;
                }
                let target = self.documents[index].target;
                let key = format!("script_editor_{}_{}", target.object, target.item);
                let source_id = egui::Id::unique((&key, "source_text"));
                if raised.contains(&target) {
                    super::widgets::expand_floater(ctx, &key);
                }
                let (title, rename_name, can_rename) = {
                    let e = &self.documents[index];
                    (
                        format!("{}{}", e.name, if e.dirty() { " *" } else { "" }),
                        e.name.clone(),
                        e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none(),
                    )
                };
                focus::claim(ctx, egui::LayerId::new(egui::Order::Middle, egui::Id::unique(&key)), source_id);
                let mut open = true;
                let mut console_pick = None;
                {
                    let documents = &mut self.documents;
                    let panels = &mut self.panels;
                    let console_panel = &mut self.console_panel;
                    let console_lines = &self.console_lines;
                    let drag_tab = &mut self.drag_tab;
                    let mut tabs_state = view::TabBarState::default();
                    Floater::new(
                        &key,
                        title,
                        ctx.content_rect().center() - Vec2::new(330.0, 260.0),
                        Vec2::new(660.0, 520.0),
                    )
                    .cascade(super::widgets::CascadeGroup::Script)
                    .allow_partial_outside()
                    .rename_title(rename_name, can_rename)
                    .show(ctx, p, &mut open, |ui| {
                        let (_, console) = view::body(
                            ui,
                            p,
                            &mut documents[index],
                            source_id,
                            None,
                            None,
                            None,
                            settings,
                            panels,
                            &mut actions,
                            &[],
                            &None,
                            &mut tabs_state,
                            drag_tab,
                            0,
                            console_panel,
                            console_lines,
                        );
                        console_pick = console;
                    });
                }
                if std::mem::take(&mut self.documents[index].tools.container_pick) {
                    if !target.object.is_nil() {
                        actions.push(Action::SelectObject(target.object));
                    } else if !self.documents[index].container_folder.is_nil() {
                        actions.push(Action::OpenFolder(self.documents[index].container_folder));
                    }
                }
                self.apply_console_pick(ctx, console_pick);
                if let Some(name) = super::widgets::take_title_rename(ctx, &key) {
                    let e = &self.documents[index];
                    if e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none() && name != e.name {
                        actions.push(Action::Rename { target, name });
                    }
                }
                {
                    let documents = &mut self.documents;
                    let panels = &mut self.panels;
                    let e = &mut documents[index];
                    if !e.closed {
                        view::dialogs(ctx, p, e, source_id, settings, panels, &mut actions);
                        if let Some(literal) = e.colors.clicked.take() {
                            e.colors.open(&mut e.source, ctx, source_id, egui::Id::unique(&key), literal);
                        }
                        e.colors.show(
                            ctx,
                            p,
                            color_prefs,
                            &mut e.source,
                            e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none() && !e.tools.processed,
                        );
                    }
                }
                if !open {
                    let e = &mut self.documents[index];
                    e.colors.cancel(&mut e.source);
                    if e.dirty() || e.saving.is_some() {
                        e.close_prompt = true;
                    } else {
                        e.closed = true;
                    }
                }
                if self.documents[index].close_prompt && !self.documents[index].closed {
                    Self::close_prompt_dialog(ctx, p, &mut self.documents[index], &mut actions, &format!("{key}_close"));
                }
            }
            self.reap_closed(ctx);
        }
        focus::find(ctx, self);
        // Draw the singleton after the editors have handled their
        // commands. In single window mode Find belongs to the tab on
        // show and stops following a document the moment its tab is
        // left; with separate windows it follows its owner window.
        let single = self.single_window;
        let search = &mut self.panels.search;
        let mut bound = false;
        if single {
            // The owning window is the one whose selected tab the
            // search follows; it stops following the moment its
            // tab is left, here as in the one-window days.
            for wi in 0..self.windows.len() {
                // The search belongs to its owner document, in
                // either pane: a Find opened from the right pane
                // must survive the draw loop below, not be closed
                // for not following the left selection.
                let mut candidates = Vec::new();
                if let Some(t) = self.windows[wi].selected {
                    candidates.push(t);
                }
                if let Some(split) = &self.windows[wi].split {
                    candidates.push(split.right);
                }
                for target in candidates {
                    let Some(index) = self.documents.iter().position(|e| e.target == target && !e.closed) else {
                        continue;
                    };
                    let key = format!("script_editor_{}_{}", target.object, target.item);
                    let id = egui::Id::unique((&key, "source_text"));
                    if search.owns(id) {
                        bound = true;
                        let win_id = self.windows[wi].id.clone();
                        let minimized = ctx
                            .data_mut(|d| d.get_persisted::<bool>(egui::Id::unique((&win_id, "minimized"))))
                            .unwrap_or(false);
                        if !minimized && let Some(parent) = ctx.memory(|m| m.area_rect(egui::Id::unique(&win_id))) {
                            let e = &mut self.documents[index];
                            view::search(
                                ctx,
                                p,
                                e,
                                id,
                                search,
                                (egui::Id::unique(&win_id), parent),
                                settings.search_prefer_left,
                            );
                        }
                        break;
                    }
                }
                if bound {
                    break;
                }
            }
        } else {
            for index in 0..self.documents.len() {
                let target = self.documents[index].target;
                let key = format!("script_editor_{}_{}", target.object, target.item);
                let id = egui::Id::unique((&key, "source_text"));
                if search.owns(id) {
                    bound = true;
                    let minimized = ctx
                        .data_mut(|d| d.get_persisted::<bool>(egui::Id::unique((&key, "minimized"))))
                        .unwrap_or(false);
                    if !minimized && let Some(parent) = ctx.memory(|m| m.area_rect(egui::Id::unique(&key))) {
                        let e = &mut self.documents[index];
                        view::search(ctx, p, e, id, search, (egui::Id::unique(&key), parent), settings.search_prefer_left);
                    }
                    break;
                }
            }
        }
        if !bound {
            search.open = false;
        }
        // An owner can change while a later editor handles Ctrl+F. Drop its
        // unused reserved UI within this pass, without drawing another search.
        for e in &mut self.documents {
            e.tools.search_slot = None;
        }
        if *color_prefs != colors_before {
            actions.push(Action::SettingsChanged);
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(target: ScriptTarget) -> String {
        format!("script_editor_{}_{}", target.object, target.item)
    }

    fn source_id(target: ScriptTarget) -> egui::Id {
        egui::Id::unique((window(target), "source_text"))
    }

    fn frame(ctx: &egui::Context, editors: &mut Editors, events: Vec<egui::Event>) -> egui::FullOutput {
        frame_settings(ctx, editors, &mut settings::ScriptSettings::default(), events)
    }

    fn frame_settings(
        ctx: &egui::Context,
        editors: &mut Editors,
        settings: &mut settings::ScriptSettings,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        frame_settings_extra(ctx, editors, settings, events, |_, _| {})
    }

    fn frame_settings_extra(
        ctx: &egui::Context,
        editors: &mut Editors,
        settings: &mut settings::ScriptSettings,
        events: Vec<egui::Event>,
        mut extra: impl FnMut(&egui::Context, &crate::theme::Palette),
    ) -> egui::FullOutput {
        let theme = crate::theme::Theme::default();
        theme.apply(ctx, 1.0);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                super::super::layout::frame(ui.ctx(), &theme.palette(), false);
                editors.show(
                    ui.ctx(),
                    &theme.palette(),
                    settings,
                    &mut super::super::color_picker::Preferences::default(),
                );
                extra(ui.ctx(), &theme.palette());
            },
        );
        // These headless frames inspect shapes and responses without a renderer.
        output.textures_delta.clear();
        output
    }

    fn settle(ctx: &egui::Context, editors: &mut Editors) {
        for _ in 0..3 {
            frame(ctx, editors, vec![]).textures_delta.clear();
        }
    }

    fn open_loaded(editors: &mut Editors, target: ScriptTarget, name: &str, source: &str) {
        let request = editors.open(target, name.into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok(source.into()));
    }

    /// Presses `target`'s tab, carries it to `to` and lets go there.
    fn drag_tab_to(
        ctx: &egui::Context,
        editors: &mut Editors,
        settings: &mut settings::ScriptSettings,
        target: ScriptTarget,
        to: egui::Pos2,
    ) {
        let wi = editors.window_of(target).expect("the tab's window");
        let start = editors.windows[wi].tabs_state.rects[&target].center();
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(to)],
            vec![egui::Event::PointerButton {
                pos: to,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(ctx, editors, settings, events);
        }
    }

    /// Whether any painted text shape reads exactly `label`.
    fn painted_text(output: &egui::FullOutput, label: &str) -> bool {
        fn find(shape: &egui::Shape, label: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.job.text == label,
                egui::Shape::Vec(inner) => inner.iter().any(|s| find(s, label)),
                _ => false,
            }
        }
        output.shapes.iter().any(|s| find(&s.shape, label))
    }

    fn doc(editors: &Editors, target: ScriptTarget) -> &Editor {
        editors.documents.iter().find(|e| e.target == target).expect("open document")
    }

    fn doc_mut(editors: &mut Editors, target: ScriptTarget) -> &mut Editor {
        editors.documents.iter_mut().find(|e| e.target == target).expect("open document")
    }

    /// Centre of the painted text `label`, through nested shape layers.
    fn text_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == label => Some(t.pos + t.galley.size() / 2.0),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|s| find(&s.shape, label))
            .unwrap_or_else(|| panic!("missing text {label:?}"))
    }

    /// Rest the pointer on `pos` for a frame (a tab's close cross
    /// only exists while its tab is hovered or selected).
    fn hover_at(ctx: &egui::Context, editors: &mut Editors, settings: &mut settings::ScriptSettings, pos: egui::Pos2) {
        frame_settings(ctx, editors, settings, vec![egui::Event::PointerMoved(pos)]);
    }

    fn click_at(ctx: &egui::Context, editors: &mut Editors, settings: &mut settings::ScriptSettings, pos: egui::Pos2) {
        for pressed in [true, false] {
            frame_settings(
                ctx,
                editors,
                settings,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    fn settle_settings(ctx: &egui::Context, editors: &mut Editors, settings: &mut settings::ScriptSettings) {
        for _ in 0..3 {
            frame_settings(ctx, editors, settings, vec![]);
        }
    }

    #[test]
    fn minimap_drag_navigates_and_toggle_releases_its_space() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let target = target(31);
        let source = (0..80).map(|n| format!("    llSay(0, \"line {n}\");\n")).collect::<String>();
        let request = editors.open(target, "Overview".into(), true, true, 0).unwrap();
        editors.loaded(request, target, Ok(source));
        let mut settings = settings::ScriptSettings::default();
        for _ in 0..3 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let rect = editors.documents[0].tools.overview_rect.expect("minimap");
        assert!(rect.width() > 40.0);
        let width_with_map = ctx.read_response(source_id(target)).unwrap().rect.width();
        let start = egui::pos2(rect.center().x, rect.top() + rect.height() * 0.1);
        let end = egui::pos2(rect.center().x, rect.top() + rect.height() * 0.9);
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(end)],
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        assert!(editors.documents[0].tools.position.0 > 60);

        settings.minimap = false;
        for _ in 0..3 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        assert!(
            editors.documents[0].tools.overview_rect.is_none(),
            "the minimap is removed when switched off"
        );
        let width_without_map = ctx.read_response(source_id(target)).unwrap().rect.width();
        assert!(width_without_map > width_with_map + 40.0, "the editor reclaims the minimap space");
    }

    #[test]
    fn minimap_fits_every_line_of_a_long_script() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let target = target(32);
        let source = (0..2_000).map(|n| format!("    llSay(0, \"line {n}\");\n")).collect::<String>();
        let request = editors.open(target, "Long".into(), true, true, 0).unwrap();
        editors.loaded(request, target, Ok(source));
        let mut settings = settings::ScriptSettings::default();
        for _ in 0..3 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let rect = editors.documents[0].tools.overview_rect.expect("minimap");
        let start = egui::pos2(rect.center().x, rect.top() + 2.0);
        let end = egui::pos2(rect.center().x, rect.bottom() - 2.0);
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(end)],
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        assert!(
            editors.documents[0].tools.position.0 > 1_800,
            "the bottom of the minimap reaches the end of a long script, got line {}",
            editors.documents[0].tools.position.0
        );
    }

    #[test]
    fn minimap_click_reaches_wrapped_rows_of_a_long_line() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let target = target(33);
        let source = format!("llSay(0, \"{}\");\n", "word ".repeat(1500));
        let request = editors.open(target, "Wrapped".into(), true, true, 0).unwrap();
        editors.loaded(request, target, Ok(source));
        let mut settings = settings::ScriptSettings::default();
        assert!(settings.word_wrap, "the long line wraps");
        for _ in 0..3 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let rect = editors.documents[0].tools.overview_rect.expect("minimap");
        // Past the 4pt inset and into the wrapped line's band, beyond
        // its first row (each row is at most 3 points tall here).
        let end = egui::pos2(rect.center().x, rect.top() + 10.0);
        for events in [
            vec![
                egui::Event::PointerMoved(end),
                egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        assert_eq!(editors.documents[0].tools.position.0, 0, "still the one logical line");
        assert!(
            editors.documents[0].tools.position.1 > 60,
            "the click lands past the first wrapped row, got column {}",
            editors.documents[0].tools.position.1
        );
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

    fn click_label(ctx: &egui::Context, editors: &mut Editors, label: &str) {
        click_label_settings(ctx, editors, &mut settings::ScriptSettings::default(), label);
    }

    fn click_label_settings(ctx: &egui::Context, editors: &mut Editors, settings: &mut settings::ScriptSettings, label: &str) {
        let output = frame_settings(ctx, editors, settings, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == label => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .expect("visible button");
        for pressed in [true, false] {
            frame_settings(
                ctx,
                editors,
                settings,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    #[test]
    fn a_failed_compile_resume_choice_can_be_cancelled_without_running_the_script() {
        let target = ScriptTarget {
            object: Uuid::from_u128(86),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();

        let Some(Action::Save { request, .. }) = editors.documents[0].save() else {
            panic!("save the invalid source")
        };
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(87),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        editors.running(target, false, None);
        editors.documents[0].set_resume_running(false);
        editors.documents[0].source = "default { state_entry() {} }".into();

        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save corrected source")
        };
        assert!(!options.running, "canceling resume must not send a live Run request");
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(88),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        editors.running(target, true, None);
        assert!(editors.take_running_confirmation_retry(target, true));
        editors.running(target, false, None);
        assert!(!editors.take_running_confirmation_retry(target, false));
        editors.documents[0].source.push_str(" // another edit");
        let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
            panic!("save after successful recovery")
        };
        assert!(!options.running, "future saves follow the confirmed Stopped recovery state");
    }

    #[test]
    fn ctrl_f_then_replace_changes_the_selected_word_whichever_way_it_was_selected() {
        // egui shrinks the editor's selection to its moving end once Find
        // takes the keyboard: the start of a word selected right to left.
        for (anchor, caret) in [(11, 16), (16, 11)] {
            let ctx = egui::Context::default();
            let mut editors = Editors::default();
            let t = target(1);
            let load = editors.open(t, "Replace selected".into(), true, true, 0).unwrap();
            editors.loaded(load, t, Ok("count = 1;\ncount += 2;\ncount_max = 3;".into()));
            settle(&ctx, &mut editors);
            let id = source_id(t);
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(anchor),
                egui::text::CCursor::new(caret),
            )));
            state.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
            settle(&ctx, &mut editors);
            frame(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            settle(&ctx, &mut editors);
            assert_eq!(editors.panels.search.query, "count");
            assert_eq!(
                editors.panels.search.active_range(&ctx, id, &editors.documents[0].source),
                Some(11..16),
                "{anchor}..{caret}: the selected word stays the active match"
            );
            editors.panels.search.replacement = "total".into();
            // The Replace button, not the replacement field's label of the same text.
            let output = frame(&ctx, &mut editors, vec![]);
            let pos = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == aurora_i18n::tr!("script-search-replace") => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .expect("visible Replace button");
            for pressed in [true, false] {
                frame(
                    &ctx,
                    &mut editors,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(
                editors.documents[0].source, "count = 1;\ntotal += 2;\ncount_max = 3;",
                "{anchor}..{caret}"
            );
        }
    }

    #[test]
    fn ctrl_f_after_find_keeps_the_found_match_for_replace_inline_and_floating() {
        fn click_text(ctx: &egui::Context, editors: &mut Editors, settings: &mut settings::ScriptSettings, label: &str) {
            // The lowest text of that label: the button, not the field label
            // "Replace" beside the floating window's replacement field.
            let output = frame_settings(ctx, editors, settings, vec![]);
            let pos = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == label => Some(t.pos + t.galley.size() * 0.5),
                    _ => None,
                })
                .max_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)))
                .expect("visible button");
            for pressed in [true, false] {
                frame_settings(
                    ctx,
                    editors,
                    settings,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        }
        for inline in [true, false] {
            let ctx = egui::Context::default();
            let mut editors = Editors::default();
            let t = ScriptTarget {
                object: Uuid::from_u128(77),
                item: Uuid::from_u128(5),
            };
            let load = editors.open(t, "Find then Ctrl+F".into(), true, true, 0).unwrap();
            editors.loaded(load, t, Ok("default\n{\n    count\n    llSay(0, \"x\");\n    count\n}\n".into()));
            let mut settings = settings::ScriptSettings {
                search_inline: inline,
                ..Default::default()
            };
            super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(100.0, 100.0), Vec2::new(900.0, 650.0));
            for _ in 0..4 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
            let id = source_id(t);
            editing::select(&ctx, id, 2..2, true);
            frame_settings(&ctx, &mut editors, &mut settings, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            for _ in 0..3 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
            editors.panels.search.query = "count".into();
            editors.panels.search.replacement = "hi".into();
            for _ in 0..2 {
                click_text(&ctx, &mut editors, &mut settings, aurora_i18n::tr!("script-search-find"));
            }
            let second = 43..48;
            assert_eq!(
                editors.panels.search.active_range(&ctx, id, &editors.documents[0].source),
                Some(second.clone()),
                "inline {inline}: Find went to the second count"
            );
            // Ctrl+F again: egui has shrunk the editor's selection to a caret,
            // which must not drop the match Find went to.
            frame_settings(&ctx, &mut editors, &mut settings, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            for _ in 0..3 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
            assert_eq!(
                editors.panels.search.active_range(&ctx, id, &editors.documents[0].source),
                Some(second),
                "inline {inline}: Ctrl+F keeps the active match"
            );
            click_text(&ctx, &mut editors, &mut settings, aurora_i18n::tr!("script-search-replace"));
            assert_eq!(
                editors.documents[0].source, "default\n{\n    count\n    llSay(0, \"x\");\n    hi\n}\n",
                "inline {inline}"
            );
        }
    }

    #[test]
    fn opening_scripts_focuses_character_zero_and_late_loads_do_not_steal_focus() {
        for object in [Uuid::nil(), Uuid::from_u128(22)] {
            let ctx = egui::Context::default();
            let mut editors = Editors::default();
            let first = ScriptTarget {
                object,
                item: Uuid::from_u128(1),
            };
            let second = ScriptTarget {
                object,
                item: Uuid::from_u128(2),
            };
            let pending = editors.open(first, "First".into(), true, true, 0).unwrap();
            settle(&ctx, &mut editors);
            let load = editors.open(second, "Second".into(), true, true, 0).unwrap();
            editors.loaded(load, second, Ok("é source".into()));
            settle(&ctx, &mut editors);
            assert!(ctx.memory(|m| m.has_focus(source_id(second))));
            assert_eq!(editing::cursor(&ctx, source_id(second)).as_sorted_char_range(), 0.into()..0.into());
            frame(&ctx, &mut editors, vec![egui::Event::Text("//".into())]);
            assert_eq!(editors.documents[1].source, "//é source");
            editors.loaded(pending, first, Ok("late source".into()));
            settle(&ctx, &mut editors);
            assert!(ctx.memory(|m| m.has_focus(source_id(second))));

            // Show the late-loaded script once (its load resets its
            // history then), place a caret, then minimize and reopen.
            editors.open(first, "First".into(), true, true, 0);
            settle(&ctx, &mut editors);
            editing::select(&ctx, source_id(first), 3..7, false);
            ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((WINDOW_ID, "minimized")), true));
            settle(&ctx, &mut editors);
            editors.open(first, "First".into(), true, true, 0);
            settle(&ctx, &mut editors);
            assert!(!super::super::widgets::floater_minimized(&ctx, WINDOW_ID));
            assert!(ctx.memory(|m| m.has_focus(source_id(first))));
            // Reopening raises the shared window and shows the tab
            // without reloading it or moving its caret (3..7 above).
            assert_eq!(editing::cursor(&ctx, source_id(first)).as_sorted_char_range(), 3.into()..7.into());
            assert_eq!(editors.documents[0].source, "late source");
        }
    }

    #[test]
    fn script_search_reuses_its_window_and_options_and_finds_in_the_new_owner() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let first = target(1);
        let second = ScriptTarget {
            object: Uuid::from_u128(22),
            item: Uuid::from_u128(2),
        };
        for target in [first, second] {
            let load = editors.open(target, "Search owner".into(), true, true, 0).unwrap();
            editors.loaded(load, target, Ok("first needle\nsecond needle".into()));
        }
        settle(&ctx, &mut editors);
        editors.open(first, "Search owner".into(), true, true, 0);
        settle(&ctx, &mut editors);
        frame(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
        settle(&ctx, &mut editors);
        assert!(editors.panels.search.owns(source_id(first)));
        editors.panels.search.query = "needle".into();
        editors.panels.search.replacement = "replacement".into();
        editors.panels.search.insensitive = false;
        editors.panels.search.up = true;
        // Rebind the still-open search, then reopen it after closing/minimizing.
        for closed in [false, true] {
            if closed {
                editors.panels.search.open = false;
                ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((dialogs::Search::WINDOW, "minimized")), true));
            }
            editors.open(second, "Search owner".into(), true, true, 0);
            settle(&ctx, &mut editors);
            frame(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            settle(&ctx, &mut editors);
            assert!(editors.panels.search.owns(source_id(second)));
            assert!(!editors.panels.search.owns(source_id(first)));
            assert_eq!(editors.panels.search.query, "needle");
            assert_eq!(editors.panels.search.replacement, "replacement");
            assert!(!editors.panels.search.insensitive);
            assert!(editors.panels.search.up);
            assert!(!super::super::widgets::floater_minimized(&ctx, dialogs::Search::WINDOW));
            assert!(ctx.memory(|m| m.has_focus(egui::Id::unique(dialogs::Search::WINDOW).with("query"))));
            frame(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            settle(&ctx, &mut editors);
            assert!(editor_focused(&ctx));
            assert!(
                editors.panels.search.owns(source_id(second)),
                "Ctrl+F keeps Find open for the same editor"
            );
            assert!(ctx.memory(|m| m.has_focus(egui::Id::unique(dialogs::Search::WINDOW).with("query"))));

            frame(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            settle(&ctx, &mut editors);
            assert!(editors.panels.search.owns(source_id(second)), "repeated Ctrl+F keeps Find open");
            assert!(ctx.memory(|m| m.has_focus(egui::Id::unique(dialogs::Search::WINDOW).with("query"))));
            frame(&ctx, &mut editors, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
            // First time: the caret is at the start, so Find (up) wraps
            // to the last match. After closing and reopening, the tab
            // keeps its caret on that match, so Find goes to the
            // previous one instead of wrapping.
            let expected = if closed { 6.into()..12.into() } else { 20.into()..26.into() };
            assert_eq!(editing::cursor(&ctx, source_id(second)).as_sorted_char_range(), expected);
            assert!(editing::cursor(&ctx, source_id(first)).is_empty());
        }
        click_label(&ctx, &mut editors, aurora_i18n::tr!("script-search-replace-all"));
        assert_eq!(editors.documents[0].source, "first needle\nsecond needle");
        assert_eq!(editors.documents[1].source, "first replacement\nsecond replacement");
        editors.documents[1].can_edit = false;
        editors.panels.search.query = "replacement".into();
        editors.panels.search.replacement = "blocked".into();
        click_label(&ctx, &mut editors, aurora_i18n::tr!("script-search-replace-all"));
        assert_eq!(editors.documents[1].source, "first replacement\nsecond replacement");
        editors.documents[1].can_edit = true;
        editors.documents[1].tools.processed = true;
        editors.documents[1].tools.processed_source = "replacement".into();
        click_label(&ctx, &mut editors, aurora_i18n::tr!("script-search-replace-all"));
        assert_eq!(editors.documents[1].tools.processed_source, "replacement");
        assert_eq!(editors.documents[1].source, "first replacement\nsecond replacement");
    }

    #[test]
    fn ctrl_f_selects_the_whole_existing_query_in_floating_and_inline_search() {
        for inline in [false, true] {
            let ctx = egui::Context::default();
            let mut editors = Editors::default();
            let target = target(1);
            let load = editors.open(target, "Select search query".into(), true, true, 0).unwrap();
            editors.loaded(load, target, Ok("source".into()));
            let mut settings = settings::ScriptSettings {
                search_inline: inline,
                ..Default::default()
            };
            // wide enough for the inline search in every language
            super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(100.0, 100.0), Vec2::new(1200.0, 650.0));
            for _ in 0..4 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
            frame_settings(&ctx, &mut editors, &mut settings, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            for _ in 0..3 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
            let search_id = egui::Id::unique(dialogs::Search::WINDOW);
            let query_id = search_id.with("query");
            let replacement_id = search_id.with("replacement");
            assert!(ctx.memory(|m| m.has_focus(query_id)));
            assert_eq!(editing::cursor(&ctx, query_id).as_sorted_char_range(), 0.into()..0.into());
            assert_eq!(
                ctx.read_response(query_id).unwrap().layer_id.id == egui::Id::unique(WINDOW_ID),
                inline
            );

            for field in [source_id(target), query_id, replacement_id] {
                editors.panels.search.query = "étoile 🌟".into();
                editors.panels.search.replacement = "replacement".into();
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
                let at = if field == source_id(target) { 0 } else { 2 };
                editing::select(&ctx, field, at..at, true);
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
                frame_settings(&ctx, &mut editors, &mut settings, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
                for _ in 0..3 {
                    frame_settings(&ctx, &mut editors, &mut settings, vec![]);
                }
                assert!(editors.panels.search.owns(source_id(target)), "Ctrl+F keeps Find open");
                assert!(ctx.memory(|m| m.has_focus(query_id)));
                frame_settings(&ctx, &mut editors, &mut settings, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
                for _ in 0..3 {
                    frame_settings(&ctx, &mut editors, &mut settings, vec![]);
                }
                assert!(editors.panels.search.owns(source_id(target)));
                assert!(ctx.memory(|m| m.has_focus(query_id)));
                assert_eq!(editors.panels.search.query, "étoile 🌟");
                assert_eq!(editing::cursor(&ctx, query_id).as_sorted_char_range(), 0.into()..8.into());
                frame_settings(&ctx, &mut editors, &mut settings, vec![egui::Event::Text("new".into())]);
                assert_eq!(editors.panels.search.query, "new");
                assert_eq!(editors.panels.search.replacement, "replacement");
                assert_eq!(editors.documents[0].source, "source");
            }
            // Finding with Enter must not reset a manually placed query caret.
            editing::select(&ctx, query_id, 1..1, true);
            frame_settings(
                &ctx,
                &mut editors,
                &mut settings,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
            );
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            assert_eq!(editing::cursor(&ctx, query_id).as_sorted_char_range(), 1.into()..1.into());
        }
    }

    #[test]
    fn script_search_tries_both_sides_then_overlays_its_owner_and_hides_with_it() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let target = target(1);
        let load = editors.open(target, "Anchored".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("source".into()));
        settle(&ctx, &mut editors);
        frame(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
        for (pos, size) in [
            (egui::pos2(100.0, 70.0), Vec2::new(660.0, 520.0)),
            (egui::pos2(430.0, 190.0), Vec2::new(660.0, 520.0)),
            (egui::pos2(260.0, 120.0), Vec2::new(900.0, 650.0)),
            (egui::pos2(850.0, 120.0), Vec2::new(660.0, 520.0)),
        ] {
            super::super::widgets::place_floater(&ctx, WINDOW_ID, pos, size);
            settle(&ctx, &mut editors);
            let parent = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).unwrap();
            let search = ctx.memory(|m| m.area_rect(egui::Id::unique(dialogs::Search::WINDOW))).unwrap();
            // wider only for the row of the two options, up to the end of its last word
            let options_end = frame(&ctx, &mut editors, vec![])
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("script-search-up") => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()).right())
                    }
                    _ => None,
                })
                .next_back()
                .expect("the option");
            let inside = search.right() - super::super::widgets::floater_chrome(&ctx).x / 2.0;
            assert!(
                search.width() < 420.0 || (options_end - inside).abs() < 1.0,
                "compact default: {search:?}, the options end at {options_end}"
            );
            let expected = if parent.right() + search.width() <= 1600.0 {
                parent.right_top()
            } else if parent.left() >= search.width() {
                egui::pos2(parent.left() - search.width(), parent.top())
            } else {
                egui::pos2(parent.right() - search.width(), editors.documents[0].tools.body_top)
            };
            assert!((search.left_top() - expected).length() < 1.5, "{parent:?} / {search:?}");
        }
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((WINDOW_ID, "minimized")), true));
        settle(&ctx, &mut editors);
        let output = frame(&ctx, &mut editors, vec![]);
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == aurora_i18n::tr!("script-search-title")))
        );
        editors.open(target, "Anchored".into(), true, true, 0);
        settle(&ctx, &mut editors);
        assert!(editors.panels.search.open);
        editors.demo_close_clean(target);
        settle(&ctx, &mut editors);
        assert!(!editors.panels.search.open);
    }

    #[test]
    fn search_moves_between_left_floating_and_inline_without_losing_fields_or_focus() {
        // Whether the toolbar fits inline depends on the width of the labels,
        // so on the interface language. That language is process-wide and
        // follows the PC's by default: English in the CI, French on a French
        // PC, where a 840 px window fitted one and not the other. Run alone and
        // check each maintained catalogue, so every PC checks the same layouts.
        const ALONE: &str = "AURORA_TEST_SCRIPT_SEARCH_LANGUAGES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(
                module_path!(),
                "::search_moves_between_left_floating_and_inline_without_losing_fields_or_focus"
            );
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
            return;
        }
        for language in ["en", "fr", "ja"] {
            aurora_i18n::select(language, None);
            assert_eq!(aurora_i18n::language(), language);
            search_moves_between_left_floating_and_inline_in_the_current_language();
        }
    }

    fn search_moves_between_left_floating_and_inline_in_the_current_language() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let target = target(1);
        let load = editors.open(target, "Responsive search".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("needle needle".into()));
        let mut settings = settings::ScriptSettings {
            search_prefer_left: true,
            search_inline: true,
            ..Default::default()
        };
        let parent_id = egui::Id::unique(WINDOW_ID);
        let search_id = egui::Id::unique(dialogs::Search::WINDOW);
        let query_id = search_id.with("query");
        super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(470.0, 120.0), Vec2::new(660.0, 650.0));
        for _ in 0..4 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        frame_settings(&ctx, &mut editors, &mut settings, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
        editors.panels.search.query = "needle".into();
        editors.panels.search.replacement = "thread".into();
        editors.panels.search.insensitive = false;
        editors.panels.search.up = true;
        for _ in 0..4 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let parent = ctx.memory(|m| m.area_rect(parent_id)).unwrap();
        let search = ctx.memory(|m| m.area_rect(search_id)).unwrap();
        assert!((search.right() - parent.left()).abs() < 1.5, "{parent:?} / {search:?}");
        assert_eq!(ctx.read_response(query_id).unwrap().layer_id.id, search_id);
        editing::select(&ctx, query_id, 2..2, true);
        // Wide cases must fit every inline control, including Whole words.
        // The header measure includes the far-end controls (picker,
        // pause, reset, save), so the wide windows grew with them.
        for (width, expected_inline) in [(1350.0, true), (1450.0, true), (660.0, false), (1350.0, true)] {
            super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(100.0, 120.0), Vec2::new(width, 650.0));
            settings.search_inline = false;
            for _ in 0..4 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
            let source_before = ctx.read_response(source_id(target)).unwrap().rect;
            settings.search_inline = true;
            for _ in 0..4 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
            let output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            let query = ctx.read_response(query_id).unwrap();
            assert_eq!(query.layer_id.id, if expected_inline { parent_id } else { search_id });
            if expected_inline {
                let parent = ctx.memory(|m| m.area_rect(parent_id)).unwrap();
                let source_after = ctx.read_response(source_id(target)).unwrap().rect;
                assert!(parent.contains_rect(query.rect) && query.rect.left() > parent.left() + parent.width() / 3.0);
                assert!(ctx.read_response(source_id(target)).unwrap().rect.top() > query.rect.bottom());
                assert!(
                    (source_after.top() - source_before.top()).abs() < 1.5,
                    "inline changed header height: {source_before:?} / {source_after:?}"
                );
                assert!(
                    (source_after.height() - source_before.height()).abs() < 1.5,
                    "inline changed source height: {source_before:?} / {source_after:?}"
                );
                let replacement = ctx.read_response(search_id.with("replacement")).unwrap().rect;
                assert!(replacement.top() > query.rect.bottom() && replacement.bottom() < source_after.top());
                assert!(
                    !output
                        .shapes
                        .iter()
                        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == aurora_i18n::tr!("script-search-title")))
                );
            }
            assert_eq!(editing::cursor(&ctx, query_id).primary.index.0, 2);
            assert!(ctx.memory(|m| m.has_focus(query_id)));
            assert_eq!(editors.panels.search.query, "needle");
            assert_eq!(editors.panels.search.replacement, "thread");
            assert!(!editors.panels.search.insensitive && editors.panels.search.up);
            // The Find button shows in both modes; only the floating panel
            // labels the query field. Some languages use one word for both.
            let texts = |label: &str| {
                output
                    .shapes
                    .iter()
                    .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == label))
                    .count()
            };
            let query_label = aurora_i18n::tr!("script-search-query");
            let find_label = aurora_i18n::tr!("script-search-find");
            let same_word = usize::from(query_label == find_label);
            assert_eq!(texts(query_label), usize::from(!expected_inline) + same_word);
            assert_eq!(texts(find_label), 1 + usize::from(!expected_inline) * same_word);
            if expected_inline {
                let label_pos = |label| {
                    output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.job.text == label => Some(t.pos),
                            _ => None,
                        })
                        .unwrap()
                };
                let find = label_pos(aurora_i18n::tr!("script-search-find"));
                let replace = label_pos(aurora_i18n::tr!("script-search-replace"));
                assert!(
                    find.x < replace.x && (find.y - replace.y).abs() < 1.5,
                    "Find before Replace on the same row"
                );
            }
        }
        editing::select(&ctx, source_id(target), 0..0, false);
        click_label_settings(&ctx, &mut editors, &mut settings, aurora_i18n::tr!("script-search-find"));
        assert_eq!(editing::cursor(&ctx, source_id(target)).as_sorted_char_range(), 7.into()..13.into());
        editors.panels.search.query = "missing".into();
        editors.panels.search.find(&ctx, source_id(target), &editors.documents[0].source);
        let source_before_status = ctx.read_response(source_id(target)).unwrap().rect;
        for _ in 0..4 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        assert_eq!(
            ctx.read_response(source_id(target)).unwrap().rect,
            source_before_status,
            "status must stay within the two toolbar rows"
        );
        editors.panels.search.query = "needle".into();
        click_label_settings(&ctx, &mut editors, &mut settings, aurora_i18n::tr!("script-search-replace-all"));
        assert_eq!(editors.documents[0].source, "thread thread");
        editors.documents[0].can_edit = false;
        editors.panels.search.query = "thread".into();
        editors.panels.search.replacement = "blocked".into();
        click_label_settings(&ctx, &mut editors, &mut settings, aurora_i18n::tr!("script-search-replace-all"));
        assert_eq!(editors.documents[0].source, "thread thread");
    }

    #[test]
    fn overlapping_search_stays_above_its_owner_without_covering_unrelated_windows() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let first = target(1);
        let second = target(2);
        for target in [first, second] {
            let load = editors.open(target, "Layer ordering".into(), true, true, 0).unwrap();
            editors.loaded(load, target, Ok("source".into()));
        }
        settle(&ctx, &mut editors);
        super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(260.0, 120.0), Vec2::new(1100.0, 650.0));
        editors.open(first, "Layer ordering".into(), true, true, 0);
        settle(&ctx, &mut editors);
        editors.panels.search.begin(&ctx, source_id(first), source_id(first), "source");
        // An unrelated window of the same editors, raised over the pair:
        // the search stays over its owner but under that one.
        editors.panels.preferences.open = true;
        settle(&ctx, &mut editors);
        let owner = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(WINDOW_ID));
        let other = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(dialogs::Preferences::WINDOW));
        let search = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(dialogs::Search::WINDOW));
        for top in [owner, other] {
            ctx.move_to_top(top);
            settle(&ctx, &mut editors);
            let layers = ctx.memory(|m| m.layer_ids().collect::<Vec<_>>());
            let at = |layer| layers.iter().position(|&l| l == layer).unwrap();
            assert!(at(search) > at(owner));
            if top == other {
                assert!(at(other) > at(search));
            }
        }
    }

    #[test]
    fn dragging_scripts_can_cross_closed_edges_but_keeps_the_title_reachable() {
        for delta in [
            egui::vec2(-2000.0, 0.0),
            egui::vec2(2000.0, 0.0),
            egui::vec2(0.0, 2000.0),
            egui::vec2(0.0, -2000.0),
        ] {
            let ctx = egui::Context::default();
            let mut editors = Editors::default();
            let target = target(1);
            let load = editors.open(target, "Reachable".into(), true, true, 0).unwrap();
            editors.loaded(load, target, Ok("source".into()));
            settle(&ctx, &mut editors);
            let id = egui::Id::unique(WINDOW_ID);
            let start = ctx.read_response(id.with("title_double_click")).unwrap().rect.center();
            frame(&ctx, &mut editors, vec![egui::Event::PointerMoved(start)]);
            frame(
                &ctx,
                &mut editors,
                vec![egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            let end = start + delta;
            frame(&ctx, &mut editors, vec![egui::Event::PointerMoved(end)]);
            frame(
                &ctx,
                &mut editors,
                vec![egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            settle(&ctx, &mut editors);
            let rect = ctx.memory(|m| m.area_rect(id)).unwrap();
            let room = super::super::layout::move_area(&ctx);
            let visible = rect.intersect(room);
            assert!(visible.width() >= super::super::layout::EDGE_GRIP - 1.5, "{delta:?}: {rect:?}");
            assert!(visible.height() >= super::super::layout::EDGE_GRIP - 1.5, "{delta:?}: {rect:?}");
            if delta.x < 0.0 {
                assert!(rect.left() < room.left());
            }
            if delta.x > 0.0 {
                assert!(rect.right() > room.right());
            }
            if delta.y > 0.0 {
                assert!(rect.bottom() > room.bottom());
            }
            assert!(rect.top() >= room.top());
            assert_eq!(
                super::super::layout::edges_for(&ctx, egui::Id::unique("ordinary_window")),
                super::super::layout::Edges::default()
            );
        }
    }

    #[test]
    fn ctrl_f_follows_script_window_activation_without_needing_source_field_focus() {
        fn show(ctx: &egui::Context, editors: &mut Editors, events: Vec<egui::Event>) -> egui::FullOutput {
            frame_settings_extra(ctx, editors, &mut settings::ScriptSettings::default(), events, |ctx, p| {
                let mut other = String::from("Another window");
                super::super::widgets::Floater::new("script_shortcut_other", "Other", egui::pos2(1200.0, 720.0), Vec2::new(260.0, 200.0))
                    .show(ctx, p, &mut true, |ui| {
                        ui.add(egui::TextEdit::singleline(&mut other).id(egui::Id::unique("script_shortcut_other_field")));
                    });
            })
        }
        fn click(ctx: &egui::Context, editors: &mut Editors, pos: egui::Pos2) {
            show(ctx, editors, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                show(
                    ctx,
                    editors,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        }
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let first = target(1);
        let second = target(2);
        // One shared window for both scripts: each script is shown by
        // opening (selecting) its tab before its area is clicked.
        for target in [first, second] {
            let load = editors.open(target, "Activation".into(), true, true, 0).unwrap();
            editors.loaded(load, target, Ok("source".into()));
            super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(200.0, 100.0), Vec2::new(660.0, 520.0));
        }
        for _ in 0..4 {
            show(&ctx, &mut editors, vec![]);
        }
        for (target, area) in [
            (first, "title"),
            (second, "header"),
            (first, "control"),
            (second, "footer"),
            (first, "menu"),
        ] {
            editors.panels.search.open = false;
            editors.open(target, "Activation".into(), true, true, 0);
            for _ in 0..2 {
                show(&ctx, &mut editors, vec![]);
            }
            let parent = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).unwrap();
            let editor = editors.documents.iter().find(|e| e.target == target).unwrap();
            let pos = match area {
                "title" => ctx
                    .read_response(egui::Id::unique(WINDOW_ID).with("title_double_click"))
                    .unwrap()
                    .rect
                    .center(),
                "header" => egui::pos2(parent.right() - 25.0, editor.tools.body_top + 8.0),
                "footer" => egui::pos2(parent.center().x, parent.bottom() - 25.0),
                _ => {
                    let label = if area == "menu" {
                        aurora_i18n::tr!("script-menu-file")
                    } else {
                        aurora_i18n::tr!("script-target-mono")
                    };
                    show(&ctx, &mut editors, vec![])
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.job.text == label && parent.contains(t.pos) => {
                                Some(t.pos + t.galley.size() * 0.5)
                            }
                            _ => None,
                        })
                        .unwrap()
                }
            };
            click(&ctx, &mut editors, pos);
            assert!(
                super::super::find_shortcut::window_takes_it(&ctx),
                "{area}: app must yield Ctrl+F to the script"
            );
            // Hovering another window does not move activation there.
            show(&ctx, &mut editors, vec![egui::Event::PointerMoved(egui::pos2(1330.0, 800.0))]);
            assert!(
                super::super::find_shortcut::window_takes_it(&ctx),
                "{area}: pointer hover must not steal it"
            );
            show(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            for _ in 0..3 {
                show(&ctx, &mut editors, vec![]);
            }
            assert!(
                editors.panels.search.owns(source_id(target)),
                "{area}: find must bind the clicked script"
            );
            assert!(ctx.memory(|m| m.has_focus(egui::Id::unique(dialogs::Search::WINDOW).with("query"))));
        }
        for outside in [
            ctx.read_response(egui::Id::unique("script_shortcut_other").with("title_double_click"))
                .unwrap()
                .rect
                .center(),
            ctx.read_response(egui::Id::unique("script_shortcut_other_field"))
                .unwrap()
                .rect
                .center(),
            egui::pos2(1560.0, 950.0),
        ] {
            editors.panels.search.open = false;
            for _ in 0..2 {
                show(&ctx, &mut editors, vec![]);
            }
            let title = ctx
                .read_response(egui::Id::unique(WINDOW_ID).with("title_double_click"))
                .unwrap()
                .rect
                .center();
            click(&ctx, &mut editors, title);
            assert!(super::super::find_shortcut::window_takes_it(&ctx));
            click(&ctx, &mut editors, outside);
            assert!(
                !super::super::find_shortcut::window_takes_it(&ctx),
                "outside click must release script Ctrl+F"
            );
            show(&ctx, &mut editors, vec![key(egui::Key::F, egui::Modifiers::COMMAND)]);
            assert!(!editors.panels.search.open);
        }
        editors.documents.clear();
        show(&ctx, &mut editors, vec![]);
        assert!(!super::super::find_shortcut::window_takes_it(&ctx));
    }

    fn target(n: u128) -> ScriptTarget {
        ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(n),
        }
    }

    #[test]
    fn a_lua_script_is_saved_for_luau_without_the_lsl_preprocessor() {
        let target = target(80);
        let mut editors = Editors::default();
        // SST_LUA in the item's low byte; other flag bits do not count
        let load = editors.open(target, "Lua".into(), true, true, 0x0100_0001).unwrap();
        editors.loaded(load, target, Ok("print(\"hi\")".into()));
        // A running reply that says Mono does not turn a Lua source into LSL.
        editors.running(target, true, Some(CompileTarget::Mono));
        let e = &mut editors.documents[0];
        e.processor_settings.preprocessor = true;
        // Every optimization pass on: the bypass must still hold.
        e.processor_settings.optimize_defaults = true;
        e.processor_settings.optimize_casts = true;
        e.processor_settings.optimize_const_globals = true;
        e.processor_settings.optimize_short_names = true;
        e.processor_settings.optimize_inline = true;
        e.processor_settings.optimize_folding = true;
        e.processor_settings.optimize_local_constants = true;
        e.processor_settings.optimize_increments = true;
        e.processor_settings.optimize_builtin_folds = true;
        e.source = "#include \"x\"
print(\"bye\")"
            .into();
        let Some(Action::Save { options, source, .. }) = e.save() else {
            panic!("a Lua source is saved at once, not preprocessed")
        };
        assert!(e.processing.is_none());
        assert_eq!(
            source,
            "#include \"x\"
print(\"bye\")"
        );
        assert_eq!(options.compile, CompileTarget::Luau);
    }

    #[test]
    fn a_running_script_resumes_after_a_compile_error_is_fixed() {
        let target = ScriptTarget {
            object: Uuid::from_u128(82),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();

        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save the invalid source")
        };
        assert!(options.running);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(83),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        editors.running(target, false, None);

        editors.documents[0].processor_settings.preprocessor = true;
        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none(), "preprocess before upload");

        let ctx = egui::Context::default();
        let palette = crate::theme::Theme::default().palette();
        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(
                    ui.ctx(),
                    &palette,
                    &mut settings,
                    &mut super::super::color_picker::Preferences::default(),
                );
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(upload_running, Some(true), "the preprocessed upload must resume the script");
    }

    #[test]
    fn a_new_stop_during_preprocessing_overrides_the_pending_upload_run_state() {
        let target = ScriptTarget {
            object: Uuid::from_u128(83),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].processor_settings.preprocessor = true;
        editors.demo_external(target);
        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());

        editors.request_running(target, false);

        let ctx = egui::Context::default();
        let palette = crate::theme::Theme::default().palette();
        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload = None;
        while std::time::Instant::now() < deadline && upload.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(
                    ui.ctx(),
                    &palette,
                    &mut settings,
                    &mut super::super::color_picker::Preferences::default(),
                );
            });
            output.textures_delta.clear();
            upload = actions.into_iter().find_map(|action| match action {
                Action::Save { request, options, .. } => Some((request, options.running)),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            upload.as_ref().map(|(_, running)| *running),
            Some(false),
            "the newer Stop must override the pending Run; status: {}, errors: {:?}",
            editors.documents[0].status,
            editors.documents[0].errors
        );
        let (request, _) = upload.expect("preprocessed upload");
        assert!(editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(88),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        ));
        let compiled = editors.take_compiled();
        assert_eq!(compiled.len(), 1);
        assert!(!compiled[0].running, "external completion must report the dispatched Stop");
    }

    #[test]
    fn optimized_save_uploads_the_generated_code_and_reopens_as_the_original_source() {
        let target = target(82);
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        let original = "integer CHANNEL_VALUE_HERE = 42;\ndefault { state_entry() { llSay((integer)CHANNEL_VALUE_HERE, \"hi\"); llSay(0, (string)(40 + 2)); } }";
        let settings = settings::ScriptSettings {
            preprocessor: true,
            optimize_defaults: true,
            optimize_casts: true,
            optimize_const_globals: true,
            optimize_short_names: true,
            optimize_inline: true,
            optimize_folding: true,
            optimize_local_constants: true,
            optimize_increments: true,
            optimize_builtin_folds: true,
            lazy_lists: false,
            switches: false,
            ..Default::default()
        };
        let e = &mut editors.documents[0];
        e.processor_settings = settings.clone();
        e.source = original.into();
        assert!(e.save().is_none());
        assert!(e.saving.is_some());
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut settings = settings;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut uploaded = None;
        while std::time::Instant::now() < until && uploaded.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default())
            });
            output.textures_delta.clear();
            for action in actions {
                if let Action::Save { request, source, .. } = action {
                    uploaded = Some((request, source));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (request, uploaded) = uploaded.expect("worker produced upload");
        // The payload after the original-source header is the optimized
        // generated code; the editable source was never rewritten.
        let generated = uploaded.split("//nfo_preprocessor_version 0\n").nth(1).expect("generated part");
        assert!(!generated.contains("CHANNEL_VALUE_HERE"), "{generated}");
        assert!(generated.contains("llSay(42, \"hi\")"), "{generated}");
        assert!(generated.contains("\"42\""), "{generated}");
        assert_eq!(preprocessor::decode(&uploaded), original);
        assert_eq!(editors.documents[0].source, original);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(83),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        editors.documents.clear();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok(uploaded));
        assert_eq!(editors.documents[0].source, original);
        assert!(!editors.documents[0].dirty());
    }

    #[test]
    fn a_newer_run_report_sets_compile_recovery_intent() {
        let target = ScriptTarget {
            object: Uuid::from_u128(86),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();

        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save the invalid source")
        };
        assert!(!options.running);
        editors.request_running(target, true);
        editors.running(target, true, None);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(87),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );

        let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
            panic!("retry the failed compile")
        };
        assert!(options.running, "recovery must use the newer reported Run choice");
    }

    #[test]
    fn uncorrelated_running_replies_do_not_replace_compile_failure_recovery() {
        let target = ScriptTarget {
            object: Uuid::from_u128(89),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.request_running(target, false);

        editors.running(target, true, None);

        assert_eq!(editors.documents[0].requested_running, Some(false));
        assert_eq!(editors.documents[0].running, Some(true));

        editors.documents[0].compile_failed = true;
        editors.documents[0].recovery_choice_explicit = false;
        editors.documents[0].resume_running = true;
        editors.documents[0].compile_failure_stop_pending = true;
        editors.running(target, false, None);
        assert!(
            editors.documents[0].resume_running,
            "the compile-failure Stop report does not erase the recovery Run"
        );
        assert!(editors.documents[0].compile_failure_stop_pending);

        editors.running(target, false, None);
        assert!(
            editors.documents[0].resume_running,
            "repeated Stopped reports do not erase the recovery Run"
        );
        assert!(editors.documents[0].compile_failure_stop_pending);

        editors.running(target, true, None);
        assert!(editors.documents[0].resume_running, "an uncorrelated Running report may be stale");
        assert!(editors.documents[0].compile_failure_stop_pending);
        editors.running(target, false, None);
        assert!(
            editors.documents[0].resume_running,
            "a later uncorrelated Stop cannot replace the recovery choice"
        );
    }

    #[test]
    fn a_running_reply_during_a_save_keeps_the_pending_live_request() {
        let target = ScriptTarget {
            object: Uuid::from_u128(90),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source.push_str(" // changed");
        let Some(Action::Save { .. }) = editors.documents[0].save() else {
            panic!("start save")
        };
        editors.request_running(target, false);

        editors.running(target, true, None);

        assert_eq!(editors.documents[0].requested_running, Some(false));
    }

    #[test]
    fn object_contents_run_change_queries_the_confirmed_state() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let object = crate::demo::action_id(118);
        let object_index = world.objects.index_of_uuid(&object).expect("demo object");
        let item = Uuid::from_u128(123456);
        let mut tool = crate::build::BuildTool::default();

        tool.set_script_running(&world, object_index, item, false);

        assert!(matches!(
            tool.out.as_slice(),
            [
                aurora_net::NetCommand::Build(aurora_net::build::BuildCmd::SetScriptRunning {
                    object_id: set_object,
                    item_id: set_item,
                    running: false,
                    ..
                }),
                aurora_net::NetCommand::Build(aurora_net::build::BuildCmd::GetScriptRunning {
                    object_id: query_object,
                    item_id: query_item,
                    ..
                })
            ] if *set_object == object && *query_object == object && *set_item == item && *query_item == item
        ));
        assert!(
            !tool.contents.running.contains_key(&(object, item)),
            "only ScriptRunning replies are confirmed state"
        );
        assert!(
            !tool.script_running_for_menu(object, item),
            "a pending Stop must make the Run action available to reverse it"
        );
        assert!(tool.take_running_confirmation_retry(object, item, true));
        assert!(!tool.take_running_confirmation_retry(object, item, false));
        assert!(!tool.take_running_confirmation_retry(object, item, true));
    }

    #[test]
    fn a_stale_status_reply_does_not_erase_a_new_live_run_choice() {
        let target = ScriptTarget {
            object: Uuid::from_u128(92),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source.push_str(" // changed");
        editors.request_running(target, true);

        editors.running(target, false, None);

        assert_eq!(editors.documents[0].requested_running, Some(true));
        let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
            panic!("save changed source")
        };
        assert!(options.running, "the stale Stopped report must not undo the newer Run choice");
    }

    #[test]
    fn a_live_run_request_expires_after_its_confirmation_retry() {
        let target = ScriptTarget {
            object: Uuid::from_u128(103),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].compile_failed = true;
        editors.documents[0].resume_running = true;
        editors.documents[0].recovery_choice_explicit = true;
        editors.request_running(target, true);

        editors.running(target, false, None);
        assert_eq!(editors.documents[0].requested_running, Some(true));
        assert!(editors.take_running_confirmation_retry(target, false));

        editors.running(target, false, None);
        assert_eq!(editors.documents[0].requested_running, None);
        assert!(!editors.documents[0].running_confirmation_retry);
        assert!(
            editors.documents[0].resume_running,
            "live request expiry preserves recovery preference"
        );
        assert!(editors.documents[0].recovery_choice_explicit);
    }

    #[test]
    fn a_refused_live_request_restores_confirmed_recovery_state() {
        let target = ScriptTarget {
            object: Uuid::from_u128(93),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].compile_failed = true;
        editors.documents[0].resume_running = false;
        editors.documents[0].recovery_choice_explicit = true;
        editors.request_running(target, false);

        editors.running_refused(target, false);

        assert_eq!(editors.documents[0].requested_running, None);
        assert!(editors.documents[0].resume_running);
        assert!(!editors.documents[0].recovery_choice_explicit);
        assert_eq!(editors.documents[0].running, Some(true));
    }

    #[test]
    fn a_run_correction_that_cannot_be_sent_clears_its_pending_request() {
        let target = ScriptTarget {
            object: Uuid::from_u128(96),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.request_running(target, false);
        editors.documents[0].running_correction = Some(false);
        assert_eq!(editors.documents[0].requested_running, Some(false));

        let correction = editors.take_running_correction(target);
        assert_eq!(correction, Some(false));
        editors.running_unavailable(target, correction.expect("correction"));

        assert_eq!(editors.documents[0].requested_running, None);
        assert!(!editors.documents[0].running_confirmation_retry);
        assert_eq!(editors.documents[0].running, Some(true));
    }

    #[test]
    fn a_recovery_run_is_retained_until_a_running_reply_confirms_it() {
        let target = ScriptTarget {
            object: Uuid::from_u128(91),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();
        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save invalid source")
        };
        assert!(options.running);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(92),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        editors.running(target, false, None);

        editors.documents[0].source = "default { state_entry() {} }".into();
        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save corrected source")
        };
        assert!(options.running);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(93),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );

        editors.documents[0].source.push_str(" // another edit");
        let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
            panic!("save before running confirmation")
        };
        assert!(options.running, "the recovery Run must survive a second save");
        let Some(pending) = editors.documents[0].saving.as_ref() else {
            panic!("second save remains pending")
        };
        let request = pending.request;
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(98),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );

        editors.running(target, true, None);
        assert_eq!(editors.documents[0].requested_running, None);
        editors.documents[0].source.push_str(" // confirmed");
        let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
            panic!("save after running confirmation")
        };
        assert!(options.running, "the confirmed simulator state remains running");
    }

    #[test]
    fn an_unconfirmed_recovery_run_is_cleared_after_its_retry_is_spent() {
        let target = ScriptTarget {
            object: Uuid::from_u128(97),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].compile_failed = true;
        editors.documents[0].resume_running = true;
        editors.documents[0].compile_failure_stop_pending = true;
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "default { state_entry() {} }".into();

        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("dispatch recovery upload")
        };
        assert!(options.running);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(98),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        assert_eq!(editors.documents[0].recovery_in_flight, Some(true));

        editors.running(target, false, None);
        assert!(editors.take_running_confirmation_retry(target, false));
        editors.running(target, false, None);
        assert_eq!(editors.documents[0].recovery_in_flight, None);

        editors.documents[0].source.push_str(" // another edit");
        let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
            panic!("save after the retry was exhausted")
        };
        assert!(!options.running, "the next save follows the simulator's Stopped reply");
    }

    #[test]
    fn a_stop_after_recovery_upload_dispatch_is_reconciled_after_success() {
        let target = ScriptTarget {
            object: Uuid::from_u128(94),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].compile_failed = true;
        editors.documents[0].resume_running = true;
        editors.documents[0].source = "default { state_entry() {} }".into();

        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("dispatch recovery upload")
        };
        assert!(options.running);
        editors.request_running(target, false);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(95),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );

        assert_eq!(editors.take_running_correction(target), Some(false));
        assert_eq!(editors.documents[0].requested_running, Some(false));
        assert_eq!(editors.take_running_correction(target), None);
    }

    #[test]
    fn a_stopped_script_stays_stopped_after_a_compile_error_is_fixed() {
        for stop_after_error in [false, true] {
            let target = ScriptTarget {
                object: Uuid::from_u128(84),
                item: Uuid::from_u128(1),
            };
            let mut editors = Editors::default();
            let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
            editors.loaded(load, target, Ok("default {}".into()));
            editors.running(target, stop_after_error, Some(CompileTarget::Mono));
            editors.documents[0].experience.selected = Some(Uuid::nil());
            editors.documents[0].source = "syntax error".into();

            let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
                panic!("save the invalid source")
            };
            assert_eq!(options.running, stop_after_error);
            if stop_after_error {
                editors.request_running(target, false);
            }
            editors.saved(
                request,
                target,
                &Ok(ScriptSaved {
                    asset: Uuid::from_u128(85),
                    compiled: false,
                    checked: true,
                    errors: vec!["syntax error".into()],
                }),
            );
            if stop_after_error {
                assert!(!editors.documents[0].resume_running);
                assert_eq!(editors.documents[0].requested_running, Some(false));
                editors.running(target, true, None);
                assert_eq!(editors.documents[0].requested_running, Some(false));
                assert!(
                    !editors.documents[0].resume_running,
                    "the stale Run reply must not replace the queued Stop"
                );
            } else {
                editors.running(target, false, None);
            }

            editors.documents[0].source = "default { state_entry() {} }".into();
            let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
                panic!("save the corrected source")
            };
            assert!(
                !options.running,
                "a stopped script (initially running={stop_after_error}) must not be resumed automatically"
            );
        }
    }

    #[test]
    fn an_lsl_script_on_the_luau_vm_keeps_it_and_the_first_reply_wins() {
        let target = target(81);
        let mut editors = Editors::default();
        let load = editors.open(target, "LSL on Luau".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::LslLuau));
        editors.running(target, false, None);
        let e = &mut editors.documents[0];
        e.source = "default { state_entry() {} }".into();
        let Some(Action::Save { options, .. }) = e.save() else {
            panic!("save")
        };
        assert_eq!(options.compile, CompileTarget::LslLuau);
        assert!(!options.running);
    }

    #[test]
    fn asynchronous_preprocessing_loads_includes_and_saves_a_snapshot_that_reopens_as_original_source() {
        let target = target(70);
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        let original = "#include \"library.lsl\"\ndefault { state_entry() { greet(); } }";
        let settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        let e = &mut editors.documents[0];
        e.processor_settings = settings.clone();
        e.source = original.into();
        assert!(e.save().is_none());
        assert!(e.saving.is_some());
        e.close_after_save = true;
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut settings = settings;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut uploaded = None;
        while std::time::Instant::now() < until && uploaded.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default())
            });
            // No renderer consumes texture updates in this headless test.
            output.textures_delta.clear();
            for action in actions {
                match action {
                    Action::Include { request, name } => {
                        assert_eq!(name, "library.lsl");
                        editors.include_asset(request, Uuid::from_u128(71));
                        editors.loaded(request, target, Ok("greet() { llOwnerSay(__ASSETID__); }".into()));
                    }
                    Action::Save { request, source, .. } => uploaded = Some((request, source)),
                    _ => {}
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (request, uploaded) = uploaded.expect("worker produced upload");
        assert!(uploaded.contains(&Uuid::from_u128(71).to_string()));
        assert_eq!(preprocessor::decode(&uploaded), original);
        assert_eq!(editors.documents[0].source, original);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(72),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        assert!(editors.documents[0].closed);
        editors.documents.clear();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok(uploaded));
        assert_eq!(editors.documents[0].source, original);
        assert!(!editors.documents[0].dirty());
    }

    #[test]
    fn failed_preprocessing_keeps_the_draft_and_emits_no_network_save() {
        let target = ScriptTarget {
            object: Uuid::from_u128(89),
            item: Uuid::from_u128(80),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        editors.documents[0].processor_settings = settings.clone();
        editors.documents[0].source = "#error test".into();
        assert!(editors.documents[0].save().is_none());
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while editors.documents[0].processing.is_some() && std::time::Instant::now() < until {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(
                    !editors
                        .show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default())
                        .iter()
                        .any(|a| matches!(a, Action::Save { .. }))
                )
            });
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let e = &editors.documents[0];
        assert!(e.processing.is_none());
        assert!(e.saving.is_none());
        assert!(e.compile_failed);
        assert!(e.dirty());
        assert_eq!(e.source, "#error test");
        assert_eq!(e.baseline, "default {}");
        assert!(!e.tools.diagnostics_processed);

        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(upload_running, Some(true), "a preprocessing error must preserve the run intent");
    }

    #[test]
    fn failed_preprocessing_uses_a_newer_simulator_status() {
        let target = ScriptTarget {
            object: Uuid::from_u128(90),
            item: Uuid::from_u128(80),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        editors.documents[0].processor_settings = settings.clone();
        editors.documents[0].source = "#error test".into();
        assert!(editors.documents[0].save().is_none());
        editors.running(target, false, None);

        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while editors.documents[0].processing.is_some() && std::time::Instant::now() < until {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(editors.documents[0].compile_failed);
        assert!(!editors.documents[0].resume_running);

        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(upload_running, Some(false), "a local error must not restore a stale Run snapshot");
    }

    #[test]
    fn a_compile_failure_recovery_run_survives_a_later_preprocessing_failure() {
        fn finish_processing(editors: &mut Editors, ctx: &egui::Context, p: &Palette, settings: &mut settings::ScriptSettings) {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while editors.documents[0].processing.is_some() && std::time::Instant::now() < until {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    editors.show(ui.ctx(), p, settings, &mut crate::ui::color_picker::Preferences::default());
                });
                output.textures_delta.clear();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(editors.documents[0].processing.is_none(), "preprocessor did not finish");
        }

        let target = ScriptTarget {
            object: Uuid::from_u128(98),
            item: Uuid::from_u128(80),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();
        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save source that fails compilation")
        };
        assert!(options.running);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(99),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        editors.running(target, false, None);
        assert!(editors.documents[0].resume_running);
        assert!(editors.documents[0].compile_failure_stop_pending);

        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        editors.documents[0].processor_settings = settings.clone();
        editors.documents[0].source = "#error local preprocessing failure".into();
        assert!(editors.documents[0].save().is_none());
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        finish_processing(&mut editors, &ctx, &p, &mut settings);
        assert!(editors.documents[0].compile_failed);
        assert!(editors.documents[0].resume_running);

        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(upload_running, Some(true), "preserve recovery Run across both failures");
    }

    #[test]
    fn uncorrelated_running_reports_during_preprocessing_preserve_recovery() {
        let target = ScriptTarget {
            object: Uuid::from_u128(99),
            item: Uuid::from_u128(80),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();
        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save source that fails compilation")
        };
        assert!(!options.running);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(100),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        editors.running(target, false, None);
        assert!(!editors.documents[0].resume_running);
        assert!(editors.documents[0].compile_failure_stop_pending);

        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        editors.documents[0].processor_settings = settings.clone();
        editors.documents[0].source = "#error local preprocessing failure".into();
        assert!(editors.documents[0].save().is_none());
        assert!(editors.documents[0].saving.is_some());
        editors.running(target, true, None);
        assert!(!editors.documents[0].resume_running);
        editors.running(target, false, None);
        assert!(!editors.documents[0].resume_running);

        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while editors.documents[0].processing.is_some() && std::time::Instant::now() < until {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(editors.documents[0].compile_failed);
        assert!(!editors.documents[0].resume_running);
        assert!(editors.documents[0].compile_failure_stop_pending);
        editors.running(target, false, None);
        assert!(
            !editors.documents[0].resume_running,
            "preprocessing-time status replies cannot supersede recovery"
        );

        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            upload_running,
            Some(false),
            "the compile-failure recovery Stop survives uncorrelated reports"
        );
    }

    #[test]
    fn a_delayed_compile_failure_stop_does_not_erase_recovery_after_preprocessing_fails() {
        let target = ScriptTarget {
            object: Uuid::from_u128(101),
            item: Uuid::from_u128(80),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();
        let Some(Action::Save { request, options, .. }) = editors.documents[0].save() else {
            panic!("save source that fails compilation")
        };
        assert!(options.running);
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(102),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        assert!(editors.documents[0].resume_running);
        assert!(editors.documents[0].compile_failure_stop_pending);

        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        editors.documents[0].processor_settings = settings.clone();
        editors.documents[0].source = "#error local preprocessing failure".into();
        assert!(editors.documents[0].save().is_none());

        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while editors.documents[0].processing.is_some() && std::time::Instant::now() < until {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(editors.documents[0].compile_failed);
        assert!(editors.documents[0].resume_running);
        assert!(editors.documents[0].compile_failure_stop_pending);

        editors.running(target, true, None);
        assert!(editors.documents[0].resume_running, "a stale Running reply preserves recovery Run");
        assert!(editors.documents[0].compile_failure_stop_pending);
        editors.running(target, false, None);
        assert!(editors.documents[0].resume_running, "the delayed compile-failure Stop is ignored");
        assert!(editors.documents[0].compile_failure_stop_pending);
        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(upload_running, Some(true), "recovery Run survives the delayed Stop reply");
    }

    #[test]
    fn an_explicit_recovery_choice_survives_repeated_preprocessing_failures() {
        fn finish_processing(editors: &mut Editors, ctx: &egui::Context, p: &Palette, settings: &mut settings::ScriptSettings) {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while editors.documents[0].processing.is_some() && std::time::Instant::now() < until {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    editors.show(ui.ctx(), p, settings, &mut crate::ui::color_picker::Preferences::default());
                });
                output.textures_delta.clear();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(editors.documents[0].processing.is_none(), "preprocessor did not finish");
        }

        let target = ScriptTarget {
            object: Uuid::from_u128(94),
            item: Uuid::from_u128(80),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        editors.documents[0].processor_settings = settings.clone();
        editors.documents[0].source = "#error first".into();
        assert!(editors.documents[0].save().is_none());
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        finish_processing(&mut editors, &ctx, &p, &mut settings);
        assert!(editors.documents[0].compile_failed);

        editors.documents[0].set_resume_running(false);
        editors.documents[0].source = "#error second".into();
        assert!(editors.documents[0].save().is_none());
        finish_processing(&mut editors, &ctx, &p, &mut settings);
        assert!(!editors.documents[0].resume_running);
        assert!(editors.documents[0].recovery_choice_explicit);

        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default());
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(upload_running, Some(false), "the explicit recovery choice must survive both errors");
    }

    #[test]
    fn a_run_during_failed_preprocessing_is_kept_for_recovery() {
        let target = ScriptTarget {
            object: Uuid::from_u128(90),
            item: Uuid::from_u128(80),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        editors.documents[0].processor_settings = settings.clone();
        editors.documents[0].source = "#error test".into();
        assert!(editors.documents[0].save().is_none());
        editors.request_running(target, true);

        let ctx = egui::Context::default();
        let palette = crate::theme::Theme::default().palette();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while editors.documents[0].processing.is_some() && std::time::Instant::now() < deadline {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(
                    !editors
                        .show(
                            ui.ctx(),
                            &palette,
                            &mut settings,
                            &mut crate::ui::color_picker::Preferences::default()
                        )
                        .iter()
                        .any(|action| matches!(action, Action::Save { .. }))
                );
            });
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(editors.documents[0].compile_failed);
        assert!(editors.documents[0].resume_running);

        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut upload_running = None;
        while std::time::Instant::now() < deadline && upload_running.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(
                    ui.ctx(),
                    &palette,
                    &mut settings,
                    &mut crate::ui::color_picker::Preferences::default(),
                );
            });
            output.textures_delta.clear();
            upload_running = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.running),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(upload_running, Some(true), "recovery must retain the newer Run request");
    }

    #[test]
    fn experience_only_changes_and_removal_are_saved_with_their_snapshot() {
        use aurora_net::scripts::experiences::ScriptExperiences;
        let mut editors = Editors::default();
        let target = ScriptTarget {
            object: Uuid::from_u128(20),
            item: Uuid::from_u128(1),
        };
        let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("original".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        let Action::Experiences { request, .. } = editors.load_experiences(target).expect("experiences") else {
            panic!("load experiences")
        };
        editors.experiences_loaded(
            request,
            target,
            ScriptExperiences {
                associated: Ok(Uuid::nil()),
                available: Ok(vec![]),
            },
        );
        assert!(!editors.documents[0].dirty());
        for id in [Uuid::from_u128(45), Uuid::nil()] {
            editors.documents[0].experience.selected = Some(id);
            assert!(!editors.prepare_exit());
            let Action::Save {
                request, options, source, ..
            } = editors.documents[0].save().expect("save association")
            else {
                panic!("save")
            };
            assert_eq!(options.experience, id);
            assert_eq!(source, "original");
            editors.saved(
                request,
                target,
                &Ok(ScriptSaved {
                    asset: Uuid::from_u128(99),
                    compiled: true,
                    checked: true,
                    errors: vec![],
                }),
            );
            assert!(!editors.documents[0].dirty());
        }
    }

    #[test]
    fn recompile_sends_an_unchanged_script_only_where_save_could() {
        // #5490: Save needs a change, Recompile does not
        let mut editors = Editors::default();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(1),
        };
        let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("original".into()));
        let e = &mut editors.documents[0];
        assert!(!e.can_save());
        assert!(e.can_compile());
        let Some(Action::Save { source, .. }) = e.recompile() else {
            panic!("recompile")
        };
        assert_eq!(source, "original");
        assert!(!e.can_compile(), "one save at a time");
        // a script the agent cannot modify is never sent
        let other = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(2),
        };
        let request = editors.open(other, "Read only".into(), true, false, 0).expect("load");
        editors.loaded(request, other, Ok("original".into()));
        let e = &mut editors.documents[1];
        assert!(!e.can_compile());
        assert!(e.recompile().is_none());
    }

    #[test]
    fn unknown_association_saves_with_none_like_firestorm_and_disconnect_rejects_metadata() {
        use aurora_net::scripts::experiences::ScriptExperiences;
        let mut editors = Editors::default();
        let target = ScriptTarget {
            object: Uuid::from_u128(20),
            item: Uuid::from_u128(1),
        };
        let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("original".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].source.push_str(" // edit");
        let Action::Experiences { request, .. } = editors.load_experiences(target).expect("experiences") else {
            panic!("load")
        };
        assert!(!editors.documents[0].can_save());
        editors.experiences_loaded(
            request,
            target,
            ScriptExperiences {
                associated: Err("unavailable".into()),
                available: Ok(vec![]),
            },
        );
        // #4993: LLScriptEdCore saves with no experience when the read fails
        assert_eq!(editors.documents[0].experience.selected, Some(Uuid::nil()));
        assert!(editors.documents[0].can_save());
        let Action::Experiences { request, .. } = editors.load_experiences(target).expect("retry") else {
            panic!("load")
        };
        editors.disconnected();
        editors.experiences_loaded(
            request,
            target,
            ScriptExperiences {
                associated: Ok(Uuid::from_u128(45)),
                available: Ok(vec![]),
            },
        );
        assert_eq!(editors.documents[0].experience.selected, Some(Uuid::nil()));
        assert!(!editors.documents[0].can_save());
    }

    #[test]
    fn loaded_sources_are_clean_and_reopening_waits_for_the_server() {
        let mut editors = Editors::default();
        for object in [Uuid::nil(), Uuid::from_u128(10)] {
            let target = ScriptTarget {
                object,
                item: Uuid::from_u128(1),
            };
            let source = "default { state_entry() { llSay(0, \"Saved source\"); } }";
            let request = editors.open(target, "Test".into(), true, true, 0).expect("request existing script");
            assert!(editors.documents[0].source.is_empty());
            assert!(!editors.documents[0].can_save());
            editors.loaded(request, target, Ok(source.into()));
            assert_eq!(editors.documents[0].source, source);
            assert!(!editors.documents[0].dirty());
            assert!(editors.prepare_exit());
            assert!(editors.demo_close_clean(target));
            let next = editors.open(target, "Test".into(), true, true, 0).expect("request again");
            assert_ne!(request, next);
            assert!(editors.documents[0].source.is_empty());
            editors.loaded(request, target, Ok("stale".into()));
            assert!(editors.documents[0].source.is_empty());
            editors.loaded(next, target, Ok(source.into()));
            assert_eq!(editors.documents[0].source, source);
            assert!(!editors.documents[0].dirty());
            editors.documents[0].source.push_str("\n// Unsaved edit");
            assert!(!editors.demo_close_clean(target));
            assert!(!editors.prepare_exit());
            editors.documents.clear();
        }
    }

    #[test]
    fn inventory_and_object_scripts_share_one_window_as_tabs() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let targets = [
            ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(1),
            },
            ScriptTarget {
                object: Uuid::from_u128(10),
                item: Uuid::from_u128(1),
            },
        ];
        for target in targets {
            let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
            editors.loaded(request, target, Ok("default { state_entry() {} }".into()));
            for _ in 0..3 {
                frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            }
        }
        assert_eq!(editors.documents.len(), 2);
        // One window, the last script opened on show, both tabs drawn.
        assert_eq!(editors.windows[0].selected, Some(targets[1]));
        assert!(
            ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).is_some(),
            "the shared window"
        );
        assert!(ctx.read_response(source_id(targets[1])).is_some(), "the selected script renders");
        assert!(ctx.read_response(source_id(targets[0])).is_none(), "the other tab does not render");
        let first_tab = editors.windows[0].tabs_state.rects[&targets[0]];
        let second_tab = editors.windows[0].tabs_state.rects[&targets[1]];
        assert!(first_tab.right() <= second_tab.left(), "tabs keep opening order");
        // Reopening the inventory script selects its tab, same name and
        // all, without replacing the object's draft or its own.
        editors.documents[0].source.push_str("\n// Unsaved draft");
        assert!(editors.open(targets[0], "Script".into(), true, true, 0).is_none());
        assert_eq!(editors.documents.len(), 2);
        assert_eq!(editors.windows[0].selected, Some(targets[0]));
        assert!(editors.documents[0].dirty());
        assert!(editors.documents[0].source.ends_with("// Unsaved draft"));
        assert!(!editors.documents[1].dirty());
        for _ in 0..3 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        assert!(ctx.read_response(source_id(targets[0])).is_some());
        assert!(ctx.read_response(source_id(targets[1])).is_none());
    }

    #[test]
    fn switching_tabs_preserves_draft_caret_selection_scroll_undo_and_processed_view() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let first = target(51);
        let second = ScriptTarget {
            object: Uuid::from_u128(7),
            item: Uuid::from_u128(52),
        };
        let long = format!(
            "integer count = 0;\n{}",
            (0..80).map(|n| format!("    llSay(0, \"line {n}\");\n")).collect::<String>()
        );
        open_loaded(&mut editors, second, "Other", "default {}\n");
        open_loaded(&mut editors, first, "Long", &long);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Scroll the long source down by dragging its minimap.
        let map = doc(&editors, first).tools.overview_rect.expect("minimap");
        let start = egui::pos2(map.center().x, map.top() + map.height() * 0.1);
        let end = egui::pos2(map.center().x, map.top() + map.height() * 0.9);
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(end)],
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        let scrolled = doc(&editors, first).tools.scroll_offset.y;
        assert!(scrolled > 50.0, "the minimap scrolled the source, got {scrolled}");
        // One undoable draft edit, a selection over it, the processed view.
        {
            let e = doc_mut(&mut editors, first);
            assert!(editing::replace(&ctx, source_id(first), &mut e.source, 0..0, "// draft\n"));
        }
        editing::select(&ctx, source_id(first), 3..7, false);
        {
            let e = doc_mut(&mut editors, first);
            e.tools.has_processed = true;
            e.tools.processed_source = format!("{long}// processed\n");
            e.tools.processed = true;
        }
        // Switch to the other tab and back by reopening it.
        editors.open(second, "Other".into(), true, true, 0);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(second));
        assert!(ctx.read_response(source_id(second)).is_some());
        assert!(ctx.read_response(source_id(first)).is_none(), "only the shown document renders");
        editors.open(first, "Long".into(), true, true, 0);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(first));
        let e = doc(&editors, first);
        assert!(
            e.source.starts_with("// draft\ninteger count"),
            "the draft survived: {:?}",
            &e.source[..20]
        );
        assert!(e.tools.processed, "the Preprocessed view survived");
        assert_eq!(
            editing::cursor(&ctx, source_id(first)).as_sorted_char_range(),
            3.into()..7.into(),
            "the selection survived"
        );
        assert!(
            (e.tools.scroll_offset.y - scrolled).abs() < 1.5,
            "the scroll offset survived: {} vs {scrolled}",
            e.tools.scroll_offset.y
        );
        // Back in the source view the scroll area itself is restored.
        doc_mut(&mut editors, first).tools.processed = false;
        settle_settings(&ctx, &mut editors, &mut settings);
        let (area, kept) = {
            let e = doc(&editors, first);
            (e.tools.scroll_id.expect("scroll area"), e.tools.scroll_offset.y)
        };
        let restored = egui::scroll_area::State::load(&ctx, area)
            .expect("scroll state")
            .unclamped_offset()
            .y;
        assert!(
            (restored - kept).abs() < 1.5,
            "the scroll area came back at {restored}, kept {kept}"
        );
        // And the draft edit is still undoable on this document: the
        // first undo lands on the edit's own checkpoint (the caret had
        // moved since), the second takes the edit back.
        let e = doc_mut(&mut editors, first);
        editing::undo(&ctx, source_id(first), &mut e.source, false);
        editing::undo(&ctx, source_id(first), &mut e.source, false);
        assert!(!e.source.starts_with("// draft"), "undo still belongs to this tab");
        assert!(e.source.starts_with("integer count"));
    }

    #[test]
    fn a_background_save_result_lands_on_its_tab_without_switching_or_focus() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let first = target(61);
        let second = ScriptTarget {
            object: Uuid::from_u128(7),
            item: Uuid::from_u128(62),
        };
        open_loaded(&mut editors, first, "First", "original\n");
        open_loaded(&mut editors, second, "Second", "other\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(second));
        // Edit the background tab and save it there.
        doc_mut(&mut editors, first).source = "edited\n".into();
        let Action::Save { request, .. } = doc_mut(&mut editors, first).save().expect("save") else {
            panic!("save action")
        };
        editors.saved(
            request,
            first,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(3),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        assert!(!doc(&editors, first).dirty(), "the acknowledgement landed on its tab");
        assert_eq!(doc(&editors, second).source, "other\n");
        assert_eq!(editors.windows[0].selected, Some(second), "no tab switch");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(ctx.memory(|m| m.has_focus(source_id(second))), "no focus stolen");
        // A refused save keeps the background tab dirty, banner and all.
        doc_mut(&mut editors, first).source = "edited again\n".into();
        let Action::Save { request, .. } = doc_mut(&mut editors, first).save().expect("save") else {
            panic!("save action")
        };
        editors.saved(request, first, &Err("offline".into()));
        assert!(doc(&editors, first).dirty());
        assert_eq!(doc(&editors, first).status, "offline");
        assert_eq!(editors.windows[0].selected, Some(second));
        // A save that should close its tab closes it only once compiled:
        // shown again as dirty here, the tab stays open.
        let Action::Save { request, .. } = doc_mut(&mut editors, first).save().expect("save") else {
            panic!("save action")
        };
        doc_mut(&mut editors, first).close_after_save = true;
        editors.saved(request, first, &Err("offline".into()));
        assert!(!doc(&editors, first).closed, "a failed save keeps the tab open");
        assert!(doc(&editors, first).save_close_failed);
        // Once it compiles, the acknowledgement closes the tab and the
        // neighbour is shown.
        let Action::Save { request, .. } = doc_mut(&mut editors, first).save().expect("save") else {
            panic!("save action")
        };
        doc_mut(&mut editors, first).close_after_save = true;
        doc_mut(&mut editors, first).save_close_failed = false;
        editors.saved(
            request,
            first,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(4),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        assert!(doc(&editors, first).closed);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.len(), 1);
        assert_eq!(editors.windows[0].selected, Some(second));
    }

    #[test]
    fn closing_clean_and_dirty_tabs_and_the_window_close_sequence() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(71);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(72),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(73),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(gamma));
        // A clean background tab closes at once, selection unmoved.
        let beta_close = editors.windows[0].tabs_state.close_rects[&beta].center();
        let beta_tab = editors.windows[0].tabs_state.rects[&beta].center();
        hover_at(&ctx, &mut editors, &mut settings, beta_tab);
        click_at(&ctx, &mut editors, &mut settings, beta_close);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.len(), 2);
        assert_eq!(editors.windows[0].selected, Some(gamma));
        // A dirty tab's close button shows it and prompts; Cancel keeps it.
        doc_mut(&mut editors, alpha).source.push_str("// unsaved\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        let alpha_close = editors.windows[0].tabs_state.close_rects[&alpha].center();
        let alpha_tab = editors.windows[0].tabs_state.rects[&alpha].center();
        hover_at(&ctx, &mut editors, &mut settings, alpha_tab);
        click_at(&ctx, &mut editors, &mut settings, alpha_close);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(alpha));
        assert!(doc(&editors, alpha).close_prompt);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("common-cancel")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!doc(&editors, alpha).close_prompt);
        assert_eq!(editors.documents.len(), 2);
        // Discard closes it and shows its neighbour.
        let alpha_close = editors.windows[0].tabs_state.close_rects[&alpha].center();
        let alpha_tab = editors.windows[0].tabs_state.rects[&alpha].center();
        hover_at(&ctx, &mut editors, &mut settings, alpha_tab);
        click_at(&ctx, &mut editors, &mut settings, alpha_close);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(doc(&editors, alpha).close_prompt);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-discard")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.len(), 1);
        assert_eq!(editors.windows[0].selected, Some(gamma));
        // The window close cross runs through unsaved tabs one at a
        // time: Gamma (dirty, first) is prompted alone, Cancel stops
        // the operation, then Discard leaves Delta to be prompted.
        let delta = target(74);
        open_loaded(&mut editors, delta, "Delta", "default {}\n");
        doc_mut(&mut editors, gamma).source.push_str("// unsaved gamma\n");
        doc_mut(&mut editors, delta).source.push_str("// unsaved delta\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        // The close cross sits left of the title bar's right edge, one
        // button right of Collapse (whose rect test mode records).
        let collapse = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("floater_minimize", WINDOW_ID))))
            .expect("collapse button");
        let close_pos = egui::pos2(collapse.right() + 6.0 + 8.0, collapse.center().y);
        click_at(&ctx, &mut editors, &mut settings, close_pos);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].closing, "the window close is in progress");
        assert_eq!(editors.windows[0].selected, Some(gamma));
        assert!(doc(&editors, gamma).close_prompt);
        assert!(!doc(&editors, delta).close_prompt, "one prompt at a time");
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("common-cancel")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!editors.windows[0].closing, "Cancel stopped the window close");
        assert_eq!(editors.documents.len(), 2);
        // Again, discarding through both leaves no window at all.
        editors.windows[0].closing = true;
        editors.advance_window_close(0);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(doc(&editors, gamma).close_prompt);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-discard")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.len(), 1);
        assert!(doc(&editors, delta).close_prompt, "Delta is prompted next");
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-discard")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.documents.is_empty(), "the window closed over its last tab");
    }

    fn right_click_at(ctx: &egui::Context, editors: &mut Editors, settings: &mut settings::ScriptSettings, pos: egui::Pos2) {
        for pressed in [true, false] {
            frame_settings(
                ctx,
                editors,
                settings,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    #[test]
    fn dragging_a_tab_reorders_it_and_selects_it() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(81);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(82),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(83),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        let order = |editors: &Editors| editors.windows[0].tabs.clone();
        // Carry Beta past Gamma and let go: it lands last, selected.
        let start = editors.windows[0].tabs_state.rects[&beta].center();
        let past_gamma = editors.windows[0].tabs_state.rects[&gamma].right() + 20.0;
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(start + egui::vec2(40.0, 0.0))],
            vec![egui::Event::PointerMoved(egui::pos2(past_gamma, start.y))],
            vec![egui::Event::PointerButton {
                pos: egui::pos2(past_gamma, start.y),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(order(&editors), [alpha, gamma, beta]);
        assert_eq!(editors.windows[0].selected, Some(beta), "the carried tab is shown");
        // And back to the front.
        let start = editors.windows[0].tabs_state.rects[&beta].center();
        let before_alpha = editors.windows[0].tabs_state.rects[&alpha].left() - 10.0;
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(egui::pos2(start.x - 60.0, start.y))],
            vec![egui::Event::PointerMoved(egui::pos2(before_alpha, start.y))],
            vec![egui::Event::PointerButton {
                pos: egui::pos2(before_alpha, start.y),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(order(&editors), [beta, alpha, gamma]);
        assert_eq!(editors.windows[0].selected, Some(beta));
    }

    #[test]
    fn detaching_a_tab_moves_it_to_its_own_window_without_losing_its_place() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(141);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(142),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(143),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default\n{\n    llSay(0, \"hi\");\n}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        // Beta carries a draft and a caret in the middle of its line.
        doc_mut(&mut editors, beta).source.push_str("// beta draft\n");
        editors.select_tab(beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        let caret = 5usize;
        editing::select(&ctx, source_id(beta), caret..caret, false);
        editors.detach_tab(&ctx, beta, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "the detached tab has its own window");
        assert_eq!(editors.windows[0].tabs, [alpha, gamma], "the first window keeps the rest, in order");
        assert_eq!(editors.windows[1].tabs, [beta]);
        assert_eq!(editors.windows[1].selected, Some(beta), "the detached tab is shown in its window");
        assert!(doc(&editors, beta).dirty(), "the draft survived the detach");
        assert_eq!(
            editing::cursor(&ctx, source_id(beta)).primary.index.0,
            caret,
            "the caret survived the detach"
        );
        // Reopening it finds its window instead of a second copy.
        assert!(editors.open(beta, "Beta".into(), true, true, 0).is_none());
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "reopening opened no new window");
        assert_eq!(editors.windows[1].selected, Some(beta));
        // Moving it back dissolves the second window.
        editors.move_tab_to_window(beta, 0, 0);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 1, "the emptied window went away");
        assert_eq!(editors.windows[0].tabs, [beta, alpha, gamma]);
        assert_eq!(editors.windows[0].selected, Some(beta));
    }

    #[test]
    fn detached_window_path_row_follows_its_documents_caret() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(181);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(182),
        };
        open_loaded(
            &mut editors,
            alpha,
            "Alpha",
            "default\n{\n    if (alpha_only) {\n        code;\n    }\n}\n",
        );
        let beta_source = "default\n{\n    if (beta_only) {\n        code;\n    }\n}\n";
        open_loaded(&mut editors, beta, "Beta", beta_source);
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Beta's caret stands inside its if block.
        let caret = beta_source.find("code").expect("beta code");
        editing::select(&ctx, source_id(beta), caret..caret, false);
        editors.detach_tab(&ctx, beta, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "the detached tab has its own window");
        assert_eq!(editors.windows[1].selected, Some(beta), "Beta shows in its window");
        let beta_doc = doc(&editors, beta);
        assert_eq!(beta_doc.tools.position.0, 3, "the caret line followed the tab");
        let row = beta_doc.tools.path_rect.expect("Beta's path row shows");
        let output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        let centre = text_center(&output, "if (beta_only)");
        assert!(
            row.contains(centre),
            "Beta's row carries its innermost header: {centre:?} in {row:?}"
        );
    }

    #[test]
    fn dragging_between_windows_moves_the_tab() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(151);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(152),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(153),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.detach_tab(&ctx, beta, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "Beta starts in its own window");
        // Press Beta in its window, drag to Alpha's left edge in the
        // first window's bar, release there.
        let start = editors.windows[1].tabs_state.rects[&beta].center();
        let dest = editors.windows[0].tabs_state.rects[&alpha];
        let drop = egui::pos2(dest.left() + 4.0, dest.center().y);
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(drop)],
            vec![egui::Event::PointerButton {
                pos: drop,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 1, "Beta's old window went away");
        assert_eq!(editors.windows[0].tabs, [beta, alpha, gamma], "Beta took the drop place");
        assert_eq!(editors.windows[0].selected, Some(beta), "the moved tab is shown");
        assert!(editors.drag_tab.is_none(), "the drag is over");
    }

    #[test]
    fn dragging_out_of_the_bar_detaches_the_tab() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(161);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(162),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(163),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default\n{\n    llSay(0, \"hi\");\n}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        doc_mut(&mut editors, beta).source.push_str("// beta draft\n");
        editors.select_tab(beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        let caret = 5usize;
        editing::select(&ctx, source_id(beta), caret..caret, false);
        // Press Beta, drag it below the bar and clear off the window
        // to the right, release: over the source itself a drop now
        // splits the pane instead of detaching (see the split tests).
        let start = editors.windows[0].tabs_state.rects[&beta].center();
        let bar = editors.windows[0].tabs_state.bar_rect.expect("tab bar");
        let source_right = doc(&editors, beta).tools.source_rect.expect("source").right();
        let drop = egui::pos2(source_right + 160.0, bar.bottom() + 90.0);
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(drop)],
            vec![egui::Event::PointerButton {
                pos: drop,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "the torn-off tab has its own window");
        assert_eq!(editors.windows[0].tabs, [alpha, gamma]);
        assert_eq!(editors.windows[1].tabs, [beta]);
        assert_eq!(editors.windows[1].selected, Some(beta));
        assert!(doc(&editors, beta).dirty(), "the draft survived the tear-off");
        assert_eq!(
            editing::cursor(&ctx, source_id(beta)).primary.index.0,
            caret,
            "the caret survived the tear-off"
        );
    }

    #[test]
    fn dragging_a_tab_to_the_right_half_splits_the_window() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(191);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(192),
        };
        let alpha_source = "default\n{\n    if (alpha_only) {\n        code;\n    }\n}\n";
        let beta_source = "default\n{\n    if (beta_only) {\n        code;\n    }\n}\n";
        open_loaded(&mut editors, alpha, "Alpha", alpha_source);
        open_loaded(&mut editors, beta, "Beta", beta_source);
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Each caret stands inside its own if block.
        let alpha_caret = alpha_source.find("code").expect("alpha code");
        let beta_caret = beta_source.find("code").expect("beta code");
        editing::select(&ctx, source_id(alpha), alpha_caret..alpha_caret, false);
        editing::select(&ctx, source_id(beta), beta_caret..beta_caret, false);
        doc_mut(&mut editors, beta).errors = (0..42).map(|i| format!("(3, {i}) boom {i}")).collect();
        settle_settings(&ctx, &mut editors, &mut settings);
        // Drag Beta's tab onto the right half of Alpha's source.
        let source_rect = doc(&editors, alpha).tools.source_rect.expect("Alpha's source");
        let drop = egui::pos2(source_rect.right() - 30.0, source_rect.center().y);
        drag_tab_to(&ctx, &mut editors, &mut settings, beta, drop);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 1, "still one window");
        assert_eq!(editors.windows[0].tabs, [alpha], "Beta left the left list");
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").tabs,
            [beta],
            "Beta holds the right list"
        );
        let split = editors.windows[0].split.as_ref().expect("split open");
        assert_eq!(split.right, beta, "Beta took the right pane");
        assert!(split.right_active, "the right pane is active");
        assert_eq!(editors.windows[0].selected, Some(alpha), "Alpha kept the left pane");
        // Each pane's breadcrumb follows its own caret.
        let output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        let alpha_row = doc(&editors, alpha).tools.path_rect.expect("Alpha's row");
        let beta_row = doc(&editors, beta).tools.path_rect.expect("Beta's row");
        assert!(
            alpha_row.contains(text_center(&output, "if (alpha_only)")),
            "Alpha's header in its row"
        );
        assert!(
            beta_row.contains(text_center(&output, "if (beta_only)")),
            "Beta's header in its row"
        );
        assert!(beta_row.left() > alpha_row.left(), "the panes stand side by side");
        // The Problems count follows the active (right) pane.
        assert!(painted_text(&output, "42"), "Beta's 42 problems are counted");
        // Clicking the left pane makes it active: the count follows.
        let left_point = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").center();
        for events in [
            vec![
                egui::Event::PointerMoved(left_point),
                egui::Event::PointerButton {
                    pos: left_point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: left_point,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            !editors.windows[0].split.as_ref().expect("split").right_active,
            "the left pane took the activation"
        );
        let output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        assert!(!painted_text(&output, "42"), "Alpha has no problems to count");
    }

    #[test]
    fn dropping_the_last_left_pane_tab_on_the_right_merges_the_panes() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(193);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(194),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(alpha));
        assert_eq!(editors.windows[0].split.as_ref().expect("split").right, beta);
        // Drag Alpha (the left pane's tab) onto the right pane.
        let right_rect = doc(&editors, beta).tools.source_rect.expect("Beta's pane");
        let drop = egui::pos2(right_rect.center().x, right_rect.center().y);
        drag_tab_to(&ctx, &mut editors, &mut settings, alpha, drop);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].split.is_none(), "the panes merged back into one");
        assert_eq!(editors.windows[0].tabs, [beta, alpha], "one list, the dragged tab last");
        assert_eq!(editors.windows[0].selected, Some(alpha), "the dragged tab is shown");
    }

    #[test]
    fn dropping_the_last_left_pane_tab_on_the_right_bar_merges_the_panes() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(197);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(198),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(199),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        editors.load_into_right_pane(0, gamma);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].tabs, [alpha], "Alpha is the left pane's last tab");
        // Drag Alpha onto the right pane's bar, at its left end.
        let right_bar = editors.windows[0]
            .split
            .as_ref()
            .expect("split")
            .tabs_state
            .bar_rect
            .expect("right bar");
        let drop = egui::pos2(right_bar.left() + 4.0, right_bar.center().y);
        drag_tab_to(&ctx, &mut editors, &mut settings, alpha, drop);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].split.is_none(), "the panes merged back into one");
        assert_eq!(
            editors.windows[0].tabs,
            [alpha, beta, gamma],
            "one list, the dragged tab at its drop place"
        );
        assert_eq!(editors.windows[0].selected, Some(alpha), "the dragged tab is shown");
    }

    #[test]
    fn dragging_the_divider_clamps_and_a_narrow_window_shows_one_pane() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(195);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(196),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        let before = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").width();
        let divider = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").right() + 4.0;
        let y = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").center().y;
        for events in [
            vec![
                egui::Event::PointerMoved(egui::pos2(divider, y)),
                egui::Event::PointerButton {
                    pos: egui::pos2(divider, y),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(egui::pos2(divider + 80.0, y))],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        let grown = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").width();
        assert!(grown > before + 40.0, "the divider drag widened the left pane: {before} -> {grown}");
        // Dragging on past the right edge stops at the right pane's minimum.
        let divider = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").right() + 4.0;
        for events in [
            vec![
                egui::Event::PointerMoved(egui::pos2(divider, y)),
                egui::Event::PointerButton {
                    pos: egui::pos2(divider, y),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(egui::pos2(divider + 3000.0, y))],
            vec![egui::Event::PointerButton {
                pos: egui::pos2(divider + 3000.0, y),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        let beta_w = doc(&editors, beta).tools.source_rect.expect("Beta's pane").width();
        assert!(beta_w >= 198.0, "the right pane keeps its minimum width: {beta_w}");
        // Narrower than both minimums: only the active pane renders.
        super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(100.0, 100.0), Vec2::new(380.0, 520.0));
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].split.is_some(), "the split record is kept");
        assert!(doc(&editors, alpha).tools.source_rect.is_none(), "the inactive pane is not drawn");
        assert!(
            editors.windows[0].tabs_state.bar_rect.is_none() && editors.windows[0].tabs_state.rects.is_empty(),
            "the undrawn pane's bar keeps no stale rects to answer a drop"
        );
        assert!(
            doc(&editors, beta).tools.source_rect.expect("Beta's pane").width() > 300.0,
            "the active pane takes the width"
        );
    }

    #[test]
    fn closing_or_detaching_the_right_pane_document_collapses_the_split() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(197);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(198),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].split.is_some());
        // Closing Beta (clean: no prompt) leaves no right document.
        editors.request_close(beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].split.is_none(), "the split collapsed");
        assert_eq!(editors.windows[0].tabs, [alpha]);
        // Detaching the right pane's document collapses it the same way.
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(199),
        };
        open_loaded(&mut editors, gamma, "Gamma", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, gamma);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].split.is_some());
        editors.detach_tab(&ctx, gamma, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "Gamma detached");
        assert!(editors.windows[0].split.is_none(), "the split collapsed on detach");
        assert_eq!(editors.windows[0].tabs, [alpha]);
    }

    #[test]
    fn each_pane_bar_loads_into_its_own_pane() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(201);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(202),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(203),
        };
        let delta = ScriptTarget {
            object: Uuid::from_u128(10),
            item: Uuid::from_u128(204),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma"), (delta, "Delta")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        editors.load_into_right_pane(0, gamma);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].tabs, [alpha, delta], "the left list holds its own tabs");
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").tabs,
            [beta, gamma],
            "the right list holds its own"
        );
        // Each pane has its own bar, drawn over its own pane.
        let left_bar = editors.windows[0].tabs_state.bar_rect.expect("left bar");
        let right_bar = editors.windows[0]
            .split
            .as_ref()
            .expect("split")
            .tabs_state
            .bar_rect
            .expect("right bar");
        assert!(right_bar.left() > left_bar.left(), "the bars stand over their panes");
        assert!(
            editors.windows[0]
                .split
                .as_ref()
                .expect("split")
                .tabs_state
                .rects
                .contains_key(&beta)
        );
        assert!(
            !editors.windows[0].tabs_state.rects.contains_key(&beta),
            "Beta is not in the left bar"
        );
        // Clicking Beta in the right bar loads it on the right only.
        let beta_right = editors.windows[0].split.as_ref().expect("split").tabs_state.rects[&beta].center();
        click_at(&ctx, &mut editors, &mut settings, beta_right);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(alpha), "the left pane is untouched");
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").right,
            beta,
            "Beta took the right pane"
        );
        // Clicking Delta in the left bar loads it on the left only.
        let delta_left = editors.windows[0].tabs_state.rects[&delta].center();
        click_at(&ctx, &mut editors, &mut settings, delta_left);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(delta), "Delta took the left pane");
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").right,
            beta,
            "the right pane is untouched"
        );
    }

    #[test]
    fn the_selected_tab_joins_its_source_frame() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(351);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(352),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Unsplit: the selected tab's face runs down to the source
        // frame's top edge (within its stroke), with no gap and no
        // line of the frame showing through under it.
        let tab = editors.windows[0].tabs_state.rects[&alpha];
        let source = doc(&editors, alpha).tools.source_rect.expect("source frame");
        assert!(
            (tab.bottom() - source.top()).abs() <= 1.5,
            "unsplit: tab bottom {} vs source top {}",
            tab.bottom(),
            source.top()
        );
        // Split: each pane's selected tab joins its own frame.
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        let left_tab = editors.windows[0].tabs_state.rects[&alpha];
        let left_source = doc(&editors, alpha).tools.source_rect.expect("left source");
        assert!(
            (left_tab.bottom() - left_source.top()).abs() <= 1.5,
            "split left: tab bottom {} vs source top {}",
            left_tab.bottom(),
            left_source.top()
        );
        let right_tab = editors.windows[0].split.as_ref().expect("split").tabs_state.rects[&beta];
        let right_source = doc(&editors, beta).tools.source_rect.expect("right source");
        // And the seam fill that erases the frame's top stroke under
        // the selected tab is actually painted there.
        let output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        fn find_seam(shape: &egui::Shape, top: f32) -> bool {
            match shape {
                egui::Shape::Rect(r) => (r.rect.height() - 2.0).abs() < 0.6 && (r.rect.top() - (top - 1.0)).abs() < 0.6,
                egui::Shape::Vec(inner) => inner.iter().any(|s| find_seam(s, top)),
                _ => false,
            }
        }
        assert!(
            output.shapes.iter().any(|s| find_seam(&s.shape, left_source.top())),
            "the seam fill erases the left frame's top stroke under its tab"
        );
        assert!(
            (right_tab.bottom() - right_source.top()).abs() <= 1.5,
            "split right: tab bottom {} vs source top {}",
            right_tab.bottom(),
            right_source.top()
        );
        // With the console closed the source keeps the layout
        // spacing the tab's attach measured too: still joined.
        editors.console_panel.open = false;
        settle_settings(&ctx, &mut editors, &mut settings);
        let tab2 = editors.windows[0].tabs_state.rects[&alpha];
        let source2 = doc(&editors, alpha).tools.source_rect.expect("source frame");
        assert!(
            (tab2.bottom() - source2.top()).abs() <= 1.5,
            "console closed: tab bottom {} vs source top {}",
            tab2.bottom(),
            source2.top()
        );
    }

    #[test]
    fn dropping_over_a_covered_windows_bar_stays_in_the_topmost_window() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(231);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(232),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(233),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        // Beta gets its own window, later in the window list; Gamma
        // joins it and splits it, so Beta has a right-pane bar.
        editors.detach_tab(&ctx, beta, None);
        editors.detach_tab(&ctx, gamma, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        let b = editors.window_of(beta).expect("beta's window");
        editors.move_tab_to_window(gamma, b, 1);
        editors.load_into_right_pane(b, gamma);
        settle_settings(&ctx, &mut editors, &mut settings);
        let a = editors.window_of(alpha).expect("alpha's window");
        assert!(a < b, "the covered window stands later in the list");
        // Stand Beta's right bar over Alpha's left bar.
        let a_bar = editors.windows[a].tabs_state.bar_rect.expect("alpha bar");
        let b_id = editors.windows[b].id.clone();
        let b_area = ctx.memory(|m| m.area_rect(egui::Id::unique(&b_id))).expect("beta area");
        let b_right_bar = editors.windows[b]
            .split
            .as_ref()
            .expect("split")
            .tabs_state
            .bar_rect
            .expect("right bar");
        let b_pos = a_bar.center() - (b_right_bar.center() - b_area.min.to_vec2());
        super::super::widgets::place_floater(&ctx, &b_id, b_pos.to_pos2(), b_area.size());
        settle_settings(&ctx, &mut editors, &mut settings);
        let a_bar = editors.windows[a].tabs_state.bar_rect.expect("alpha bar");
        let b_right_bar = editors.windows[b]
            .split
            .as_ref()
            .expect("split")
            .tabs_state
            .bar_rect
            .expect("right bar");
        let overlap = egui::Rect::from_min_max(
            egui::pos2(a_bar.left().max(b_right_bar.left()), a_bar.top().max(b_right_bar.top())),
            egui::pos2(a_bar.right().min(b_right_bar.right()), a_bar.bottom().min(b_right_bar.bottom())),
        );
        assert!(
            overlap.width() > 1.0 && overlap.height() > 1.0,
            "bars overlap: {a_bar:?} vs {b_right_bar:?}"
        );
        // Raise Alpha's window over Beta's (egui area order, which the
        // windows vec order does not follow).
        let raise_point = egui::pos2(a_bar.right() - 30.0, a_bar.center().y);
        let b_area = ctx.memory(|m| m.area_rect(egui::Id::unique(&b_id))).expect("beta area");
        assert!(
            !b_area.contains(raise_point),
            "raise point {raise_point:?} is covered by {b_area:?}"
        );
        let layer = ctx.layer_id_at(raise_point).expect("alpha layer");
        ctx.memory_mut(|m| m.areas_mut().move_to_top(layer));
        settle_settings(&ctx, &mut editors, &mut settings);
        // Drop Alpha's tab on the overlap: Beta's right bar also
        // contains the point, but Alpha is on top, so the tab must
        // stay in Alpha's window (a reorder there), not move into Beta.
        editors.drag_tab = Some(view::TabDrag {
            target: alpha,
            grab_dx: 0.0,
            grab_dy: 0.0,
            width: 90.0,
            from: 0,
            from_window: a,
            from_right: false,
            viewport: egui::ViewportId::ROOT,
            insert_at: 0,
            torn_off: false,
            over_window: None,
            name: "Alpha".into(),
            dirty: false,
            lua: false,
        });
        frame_settings(&ctx, &mut editors, &mut settings, vec![egui::Event::PointerMoved(overlap.center())]);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[a].tabs, [alpha], "Alpha stayed in the topmost window");
        assert_eq!(editors.windows[b].tabs, [beta], "Beta's left list unchanged");
        assert_eq!(
            editors.windows[b].split.as_ref().expect("split").tabs,
            [gamma],
            "the covered right pane did not take the tab"
        );
    }

    #[test]
    fn closing_the_active_right_tab_focuses_the_surviving_tab() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(241);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(242),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(243),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.load_into_right_pane(0, beta);
        editors.move_tab_to_pane(gamma, 0, true, 1);
        editors.select_tab(beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(ctx.memory(|m| m.focused()), Some(source_id(beta)), "the right tab has the keyboard");
        editors.request_close(beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(source_id(gamma)),
            "focus moves to the surviving right tab"
        );
        editors.request_close(gamma);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(source_id(alpha)),
            "the split collapsed: focus is the left tab's"
        );
    }

    #[test]
    fn dropping_a_tab_on_the_other_panes_bar_loads_it_there() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(211);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(212),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(213),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Carry Gamma from the left bar onto the right bar, over Beta.
        let drop = editors.windows[0].split.as_ref().expect("split").tabs_state.rects[&beta].center();
        drag_tab_to(&ctx, &mut editors, &mut settings, gamma, drop);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].tabs, [alpha], "Gamma left the left list");
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").tabs,
            [gamma, beta],
            "the drop moved Gamma into the right list, not reordered"
        );
        // Gamma joined the right pane's own list and is shown there;
        // the left pane keeps Alpha (no swap: Beta stays on the right).
        assert_eq!(editors.windows[0].selected, Some(alpha), "the left pane is untouched");
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").right,
            gamma,
            "Gamma took the right pane"
        );
    }

    #[test]
    fn dropping_a_tab_on_another_split_windows_right_pane_joins_that_pane() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(241);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(242),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(243),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        editors.detach_tab(&ctx, gamma, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "Gamma starts in its own single window");
        // Stand the windows apart so the drop point is the split
        // window's alone, then redraw so the rects follow.
        let split_id = editors.windows[0].id.clone();
        let single_id = editors.windows[1].id.clone();
        super::super::widgets::place_floater(&ctx, &split_id, egui::pos2(80.0, 80.0), Vec2::new(660.0, 520.0));
        super::super::widgets::place_floater(&ctx, &single_id, egui::pos2(820.0, 80.0), Vec2::new(660.0, 520.0));
        settle_settings(&ctx, &mut editors, &mut settings);
        // Carry Gamma onto the split window's right pane source.
        let drop = doc(&editors, beta).tools.source_rect.expect("Beta's pane").center();
        drag_tab_to(&ctx, &mut editors, &mut settings, gamma, drop);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 1, "Gamma's single window went away");
        assert_eq!(editors.windows[0].tabs, [alpha], "Gamma did not join the left pane");
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").tabs,
            [beta, gamma],
            "Gamma joined the right pane it was dropped on"
        );
        assert_eq!(
            editors.windows[0].split.as_ref().expect("split").right,
            gamma,
            "Gamma is shown on the right"
        );
        assert_eq!(editors.windows[0].selected, Some(alpha), "the left pane is untouched");
    }

    #[test]
    fn right_pane_context_menu_commands_reach_its_document() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(261);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(262),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default { state_entry() { llSay(0, \"a\"); } }\n");
        open_loaded(&mut editors, beta, "Beta", "default { state_entry() { llSay(0, \"b\"); } }\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Right-click Beta's source in the right pane, Select all.
        let on_beta = doc(&editors, beta).tools.source_rect.expect("Beta's pane").min + Vec2::new(60.0, 24.0);
        right_click_at(&ctx, &mut editors, &mut settings, on_beta);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-edit-select-all")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        let beta_len = doc(&editors, beta).source.chars().count();
        let range = editing::cursor(&ctx, source_id(beta));
        assert_eq!(
            (
                range.primary.index.0.min(range.secondary.index.0),
                range.primary.index.0.max(range.secondary.index.0)
            ),
            (0, beta_len),
            "Select all landed in the right pane's document"
        );
        // And Cut from the same menu empties Beta, not Alpha.
        right_click_at(&ctx, &mut editors, &mut settings, on_beta);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-edit-cut")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            doc(&editors, beta).source.trim().is_empty(),
            "Cut emptied the right pane's document"
        );
        assert!(
            doc(&editors, alpha).source.contains("llSay(0, \"a\")"),
            "the left pane is untouched"
        );
    }

    #[test]
    fn find_opened_from_the_right_pane_stays_open() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(271);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(272),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default { state_entry() { llSay(0, \"a\"); } }\n");
        open_loaded(&mut editors, beta, "Beta", "default { state_entry() { llSay(0, \"b\"); } }\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Find opened on the right pane's document (as Ctrl+F there
        // does through focus::find): the draw loop must keep it.
        let beta_source = doc(&editors, beta).source.clone();
        editors.panels.search.begin(&ctx, source_id(beta), source_id(beta), &beta_source);
        editors.panels.search.query = "llSay".into();
        editors.panels.search.find(&ctx, source_id(beta), &beta_source);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.panels.search.open, "Find from the right pane stays open");
        assert!(
            editors.panels.search.owns(source_id(beta)),
            "Find still owns the right pane's document"
        );
    }

    #[test]
    fn pressing_in_the_other_pane_activates_it_the_same_frame() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(221);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(222),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].split.as_ref().expect("split").right_active);
        // One frame with the press landing in the left pane: the flip
        // must already have happened when that frame returns.
        let point = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").center();
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            !editors.windows[0].split.as_ref().expect("split").right_active,
            "the pressed pane is active in the same frame"
        );
    }

    #[test]
    fn dropping_a_tab_on_another_windows_left_pane_keeps_the_split() {
        // (drop point on the split window, how its left list reads after)
        for on_bar in [false, true] {
            let ctx = egui::Context::default();
            let mut editors = Editors::default();
            let mut settings = settings::ScriptSettings::default();
            let alpha = target(301);
            let beta = ScriptTarget {
                object: Uuid::from_u128(8),
                item: Uuid::from_u128(302),
            };
            let gamma = ScriptTarget {
                object: Uuid::from_u128(9),
                item: Uuid::from_u128(303),
            };
            for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
                open_loaded(&mut editors, target, name, "default {}\n");
            }
            settle_settings(&ctx, &mut editors, &mut settings);
            editors.select_tab(alpha);
            editors.load_into_right_pane(0, beta);
            editors.detach_tab(&ctx, gamma, None);
            settle_settings(&ctx, &mut editors, &mut settings);
            assert_eq!(editors.windows.len(), 2, "Gamma starts in its own single window");
            let split_id = editors.windows[0].id.clone();
            let single_id = editors.windows[1].id.clone();
            super::super::widgets::place_floater(&ctx, &split_id, egui::pos2(80.0, 80.0), Vec2::new(660.0, 520.0));
            super::super::widgets::place_floater(&ctx, &single_id, egui::pos2(820.0, 80.0), Vec2::new(660.0, 520.0));
            settle_settings(&ctx, &mut editors, &mut settings);
            let drop = if on_bar {
                editors.windows[0].tabs_state.rects[&alpha].center()
            } else {
                doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").center()
            };
            drag_tab_to(&ctx, &mut editors, &mut settings, gamma, drop);
            settle_settings(&ctx, &mut editors, &mut settings);
            assert_eq!(editors.windows.len(), 1, "Gamma's single window went away (on_bar={on_bar})");
            let split = editors.windows[0].split.as_ref().expect("the split survived the drop");
            assert_eq!(split.tabs, [beta], "the right pane kept its tab (on_bar={on_bar})");
            assert!(
                editors.windows[0].tabs.contains(&gamma),
                "Gamma joined the left pane (on_bar={on_bar}): {:?}",
                editors.windows[0].tabs
            );
            assert_eq!(
                editors.windows[0].selected,
                Some(gamma),
                "Gamma is shown on the left (on_bar={on_bar})"
            );
        }
    }

    #[test]
    fn detaching_at_the_right_edge_lands_at_the_cursor() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(321);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(322),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        // Let Beta go near the right edge: the new window lands
        // there (title grip showing), not clamped fully inside.
        let screen = ctx.content_rect();
        let want = egui::pos2(screen.right() - 100.0, screen.top() + 80.0);
        editors.detach_tab(&ctx, beta, Some(want));
        settle_settings(&ctx, &mut editors, &mut settings);
        let id = editors.windows.last().expect("detached window").id.clone();
        let rect = ctx
            .memory(|m| m.area_rect(egui::Id::unique(&id)))
            .expect("the detached window is shown");
        assert!(
            rect.min.x > screen.right() - rect.width(),
            "the window stands past the fully-inside clamp: {rect:?} in {screen:?}"
        );
        assert!(
            rect.min.x <= screen.right() - 95.0,
            "but its title grip stays in reach: {rect:?} in {screen:?}"
        );
        // And its title bar itself intersects the screen (checked
        // after settling frames, so the placement frame and the
        // next frames agree).
        let title = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), super::super::layout::TITLE_BAR_H));
        assert!(
            title.intersect(screen).height() > 0.0 && title.intersect(screen).width() > 0.0,
            "the title bar shows on screen: {title:?} in {screen:?}"
        );
    }

    #[test]
    fn clicking_the_inactive_panes_minimap_keeps_it_active() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(291);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(292),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default { state_entry() { llSay(0, \"a\"); } }\n");
        open_loaded(&mut editors, beta, "Beta", "default { state_entry() { llSay(0, \"b\"); } }\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            editors.windows[0].split.as_ref().expect("split").right_active,
            "the right pane starts active"
        );
        // Press on the left pane's minimap rail: the flip must stick
        // after release, when focus tracking would otherwise pull
        // the active pane back to the right (the flicker).
        let rail = doc(&editors, alpha).tools.overview_rect.expect("the left minimap rail");
        let point = rail.center();
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            !editors.windows[0].split.as_ref().expect("split").right_active,
            "the press flipped to the left pane"
        );
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            !editors.windows[0].split.as_ref().expect("split").right_active,
            "the left pane stayed active after the release"
        );
        assert!(
            ctx.memory(|m| m.has_focus(source_id(alpha))),
            "the keyboard followed the press into the left pane"
        );
    }

    #[test]
    fn a_press_on_a_covered_split_window_does_not_activate_its_pane() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(311);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(312),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(313),
        };
        let delta = ScriptTarget {
            object: Uuid::from_u128(10),
            item: Uuid::from_u128(314),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma"), (delta, "Delta")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        editors.detach_tab(&ctx, gamma, None);
        editors.move_tab_to_pane(delta, 1, true, 0);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2);
        assert!(editors.windows[0].split.as_ref().expect("split").right_active);
        assert!(editors.windows[1].split.as_ref().expect("split").right_active);
        // Both windows stand at the same place: the later one is on top.
        for w in [&editors.windows[0].id.clone(), &editors.windows[1].id.clone()] {
            super::super::widgets::place_floater(&ctx, w, egui::pos2(80.0, 80.0), Vec2::new(660.0, 520.0));
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        // Press inside the shared left pane area.
        let point = doc(&editors, alpha).tools.source_rect.expect("Alpha's pane").min + Vec2::new(40.0, 40.0);
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            !editors.windows[1].split.as_ref().expect("split").right_active,
            "the topmost window flipped to its left pane"
        );
        assert!(
            editors.windows[0].split.as_ref().expect("split").right_active,
            "the covered window did not react to the press"
        );
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            editors.windows[0].split.as_ref().expect("split").right_active,
            "the covered window stayed put"
        );
    }

    #[test]
    fn a_press_on_an_unrelated_window_in_front_does_not_change_the_pane() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(291);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(292),
        };
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        editors.select_tab(alpha);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            !editors.windows[0].split.as_ref().expect("split").right_active,
            "the left pane is active"
        );
        // An unrelated floater stands in front of the right pane.
        let right_rect = doc(&editors, beta).tools.source_rect.expect("right pane");
        super::super::widgets::place_floater(
            &ctx,
            "cover_win",
            right_rect.min - Vec2::new(40.0, 40.0),
            right_rect.size() + Vec2::new(80.0, 80.0),
        );
        let mut cover_open = true;
        for _ in 0..3 {
            frame_settings_extra(&ctx, &mut editors, &mut settings, vec![], |c, p| {
                if cover_open {
                    super::super::widgets::Floater::new("cover_win", "Cover", egui::pos2(0.0, 0.0), Vec2::new(200.0, 150.0))
                        .allow_partial_outside()
                        .show(c, p, &mut cover_open, |ui| {
                            ui.label("cover");
                        });
                }
            });
        }
        // Clicking the covering window over the right pane must not
        // flip the editor behind it to that pane.
        click_at(&ctx, &mut editors, &mut settings, right_rect.center());
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            !editors.windows[0].split.as_ref().expect("split").right_active,
            "the covered right pane did not become active"
        );
        assert_eq!(editors.windows[0].selected, Some(alpha), "the left pane still shows");
        // With the covering window gone the same click does flip.
        cover_open = false;
        frame_settings_extra(&ctx, &mut editors, &mut settings, vec![], |c, p| {
            if cover_open {
                super::super::widgets::Floater::new("cover_win", "Cover", egui::pos2(0.0, 0.0), Vec2::new(200.0, 150.0))
                    .allow_partial_outside()
                    .show(c, p, &mut cover_open, |ui| {
                        ui.label("cover");
                    });
            }
        });
        settle_settings(&ctx, &mut editors, &mut settings);
        click_at(&ctx, &mut editors, &mut settings, right_rect.center());
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            editors.windows[0].split.as_ref().expect("split").right_active,
            "the uncovered right pane took the press"
        );
    }

    #[test]
    fn escape_cancels_a_tab_drag() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(171);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(172),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        let start = editors.windows[0].tabs_state.rects[&beta].center();
        let bar = editors.windows[0].tabs_state.bar_rect.expect("tab bar");
        let below = egui::pos2(start.x, bar.bottom() + 90.0);
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(below)],
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
            vec![egui::Event::PointerButton {
                pos: below,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 1, "Escape detached nothing");
        assert_eq!(editors.windows[0].tabs, [alpha, beta], "the order is untouched");
        assert!(editors.drag_tab.is_none(), "the drag is over");
    }

    #[test]
    fn tab_context_menu_closes_others_then_all_through_the_prompts() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(91);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(92),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(93),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        doc_mut(&mut editors, beta).source.push_str("// beta draft\n");
        doc_mut(&mut editors, gamma).source.push_str("// gamma draft\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        // Close the others from Beta's menu: Alpha (clean) goes at
        // once, Gamma (dirty) is prompted, Beta stays throughout.
        let beta_tab = editors.windows[0].tabs_state.rects[&beta].center();
        right_click_at(&ctx, &mut editors, &mut settings, beta_tab);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-tab-close-others")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.iter().map(|e| e.target).collect::<Vec<_>>(), [beta, gamma]);
        assert_eq!(editors.windows[0].selected, Some(gamma));
        assert!(doc(&editors, gamma).close_prompt);
        // Cancel stops it and shows the tab that was kept.
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("common-cancel")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!editors.windows[0].closing);
        assert_eq!(editors.windows[0].selected, Some(beta));
        assert_eq!(editors.documents.len(), 2);
        // Close all from Beta's menu prompts each unsaved tab in turn.
        let beta_tab = editors.windows[0].tabs_state.rects[&beta].center();
        right_click_at(&ctx, &mut editors, &mut settings, beta_tab);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-tab-close-all")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(doc(&editors, beta).close_prompt);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-discard")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.len(), 1);
        assert!(doc(&editors, gamma).close_prompt);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-discard")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.documents.is_empty(), "Close all left no tabs");
    }

    /// Centre of the last painted `label` (a prompt drawn after the
    /// editor's own same-named button, for instance).
    fn text_center_last(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        fn collect(shape: &egui::Shape, label: &str, found: &mut Vec<egui::Pos2>) {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == label => found.push(t.pos + t.galley.size() / 2.0),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, label, found)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        output.shapes.iter().for_each(|s| collect(&s.shape, label, &mut found));
        *found.last().unwrap_or_else(|| panic!("missing text {label:?}"))
    }

    #[test]
    fn split_tab_menu_splits_a_tab_to_the_right_unless_it_is_active() {
        fn has_text(output: &egui::FullOutput, label: &str) -> bool {
            fn find(shape: &egui::Shape, label: &str) -> bool {
                match shape {
                    egui::Shape::Text(t) if t.galley.job.text == label => true,
                    egui::Shape::Vec(shapes) => shapes.iter().any(|s| find(s, label)),
                    _ => false,
                }
            }
            output.shapes.iter().any(|s| find(&s.shape, label))
        }
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(96);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(97),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(98),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        // Beta is not the active tab: its menu offers the split.
        let beta_tab = editors.windows[0].tabs_state.rects[&beta].center();
        right_click_at(&ctx, &mut editors, &mut settings, beta_tab);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-tab-split-right")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].tabs, [alpha, gamma], "Beta left the left list");
        let split = editors.windows[0].split.as_ref().expect("the menu split the window");
        assert_eq!(split.tabs, [beta], "Beta holds the right list");
        assert_eq!(split.right, beta, "Beta is shown on the right");
        assert!(split.right_active, "the right pane became active");
        assert_eq!(editors.windows[0].selected, Some(alpha), "the left pane is untouched");
        // Beta is now the active tab: its own menu offers no split.
        let beta_right = editors.windows[0].split.as_ref().expect("split").tabs_state.rects[&beta].center();
        right_click_at(&ctx, &mut editors, &mut settings, beta_right);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        assert!(
            !has_text(&out, aurora_i18n::tr!("script-tab-split-right")),
            "the active tab offers no split entry"
        );
    }

    #[test]
    fn switching_tabs_during_a_window_close_keeps_its_prompt() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(99);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(100),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(101),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        doc_mut(&mut editors, alpha).source.push_str("// alpha draft\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.select_tab(alpha);
        editors.load_into_right_pane(0, beta);
        settle_settings(&ctx, &mut editors, &mut settings);
        // Close all: Alpha (dirty, left pane) is prompted in turn.
        editors.request_close_all(0);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(doc(&editors, alpha).close_prompt, "Alpha's save prompt is up");
        // Swapping the left pane to Gamma must not cancel the prompt
        // for a frame and snap the view back to Alpha.
        editors.select_tab(gamma);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(
            editors.windows[0].selected,
            Some(gamma),
            "the view stayed where the user swapped to"
        );
        assert!(doc(&editors, alpha).close_prompt, "the prompt survived the swap");
        assert!(editors.windows[0].closing, "the close sequence is still running");
        assert_eq!(editors.documents.len(), 3, "nothing closed under the prompt");
    }

    #[test]
    fn separate_windows_mode_gives_each_script_its_own_window() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings {
            single_window: false,
            ..Default::default()
        };
        let first = target(95);
        let second = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(96),
        };
        open_loaded(&mut editors, first, "First", "default {}\n");
        open_loaded(&mut editors, second, "Second", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!editors.single_window, "the setting switched the mode");
        assert!(editors.windows.is_empty(), "no tabbed windows with separate windows");
        assert!(ctx.read_response(source_id(first)).is_some(), "the first window renders");
        assert!(ctx.read_response(source_id(second)).is_some(), "the second window renders too");
        assert!(ctx.memory(|m| m.area_rect(egui::Id::unique(window(first)))).is_some());
        assert!(ctx.memory(|m| m.area_rect(egui::Id::unique(window(second)))).is_some());
        // Reopening in this mode raises its window at character zero,
        // as a reopened window always did.
        editing::select(&ctx, source_id(first), 3..5, false);
        assert!(editors.open(first, "First".into(), true, true, 0).is_none());
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(ctx.memory(|m| m.has_focus(source_id(first))));
        assert_eq!(editing::cursor(&ctx, source_id(first)).as_sorted_char_range(), 0.into()..0.into());
        // A minimized separate window expands again when its script is
        // reopened (its raise is recorded by the shared pre-loop).
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((window(second), "minimized")), true));
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(super::super::widgets::floater_minimized(&ctx, &window(second)));
        assert!(editors.open(second, "Second".into(), true, true, 0).is_none());
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            !super::super::widgets::floater_minimized(&ctx, &window(second)),
            "reopening expanded it"
        );
        assert!(ctx.memory(|m| m.area_rect(egui::Id::unique(window(second)))).is_some());
        // Back to single window mode the tabs return, one rendering.
        settings.single_window = true;
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.single_window);
        assert!(editors.windows[0].tabs_state.bar_rect.is_some(), "the tab bar is back");
        assert!(
            ctx.read_response(source_id(first)).is_some() != ctx.read_response(source_id(second)).is_some(),
            "exactly one tab renders"
        );
        assert_eq!(
            editors.windows[0].selected,
            Some(second),
            "the tab selected for single mode is shown"
        );
    }

    #[test]
    fn minimap_shows_even_when_the_script_fits() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        assert!(settings.minimap);
        let short = target(131);
        open_loaded(&mut editors, short, "Short", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            doc(&editors, short).tools.overview_rect.is_some(),
            "a fitting script still shows its minimap"
        );
        let long = target(132);
        let source = (0..200).map(|n| format!("    llSay(0, \"line {n}\");\n")).collect::<String>();
        open_loaded(&mut editors, long, "Long", &source);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(doc(&editors, long).tools.overview_rect.is_some(), "a long script shows its minimap");
    }

    #[test]
    fn chevron_scrolling_sticks_and_offscreen_tabs_stay_clickable() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let mut targets = Vec::new();
        for n in 0..12 {
            let target = ScriptTarget {
                object: Uuid::from_u128(20 + n),
                item: Uuid::from_u128(100 + n),
            };
            targets.push(target);
            open_loaded(&mut editors, target, &format!("A very long script name {n}"), "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        // Back to the first tab (revealed once), then scroll away from
        // it with the chevron: the offset must stick, not snap back.
        assert!(
            editors
                .open(targets[0], "A very long script name 0".into(), true, true, 0)
                .is_none()
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(
            editors.windows[0].tabs_state.scroll < 10.0,
            "revealed back at the start: {}",
            editors.windows[0].tabs_state.scroll
        );
        let right = editors.windows[0]
            .tabs_state
            .scroll_right
            .expect("chevrons when overflowing")
            .center();
        click_at(&ctx, &mut editors, &mut settings, right);
        click_at(&ctx, &mut editors, &mut settings, right);
        settle_settings(&ctx, &mut editors, &mut settings);
        let scrolled = editors.windows[0].tabs_state.scroll;
        assert!(scrolled > 0.0, "the chevron scrolled: {scrolled}");
        assert_eq!(editors.windows[0].selected, Some(targets[0]), "scrolling does not select");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].tabs_state.scroll, scrolled, "the offset sticks");
        // A tab that was off-screen is in view now and clickable.
        let bar = editors.windows[0].tabs_state.bar_rect.expect("tab bar");
        let tab = editors.windows[0].tabs_state.rects[&targets[8]];
        let visible = tab.intersect(bar);
        assert!(visible.width() > 20.0, "tab 8 in view: {tab:?} in {bar:?}");
        click_at(&ctx, &mut editors, &mut settings, visible.center());
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(targets[8]));
    }

    #[test]
    fn returning_to_single_window_mode_reveals_the_selected_tab() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let mut targets = Vec::new();
        for n in 0..12 {
            let target = ScriptTarget {
                object: Uuid::from_u128(20 + n),
                item: Uuid::from_u128(100 + n),
            };
            targets.push(target);
            open_loaded(&mut editors, target, &format!("A very long script name {n}"), "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        // Reveal the last tab, then leave and re-enter single window
        // mode: the mode reset must not strand the selection
        // off-screen at scroll zero.
        assert!(
            editors
                .open(targets[11], "A very long script name 11".into(), true, true, 0)
                .is_none()
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        let bar = editors.windows[0].tabs_state.bar_rect.expect("tab bar");
        let tab = editors.windows[0].tabs_state.rects[&targets[11]];
        assert!(tab.intersect(bar).width() > 20.0, "the last tab is in view: {tab:?} in {bar:?}");
        settings.single_window = false;
        settle_settings(&ctx, &mut editors, &mut settings);
        settings.single_window = true;
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(targets[11]), "the selection survives the toggles");
        let bar = editors.windows[0].tabs_state.bar_rect.expect("tab bar");
        let tab = editors.windows[0].tabs_state.rects[&targets[11]];
        assert!(
            tab.intersect(bar).width() > 20.0,
            "the selected tab is revealed again: {tab:?} in {bar:?}"
        );
    }

    #[test]
    fn a_tab_reaped_mid_drag_reorders_the_carried_tab() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(101);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(102),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(103),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        // Alpha is saving to close after its acknowledgement.
        doc_mut(&mut editors, alpha).source.push_str("// draft\n");
        let Action::Save { request, .. } = doc_mut(&mut editors, alpha).save().expect("save alpha") else {
            panic!("save action")
        };
        doc_mut(&mut editors, alpha).close_after_save = true;
        // Pick Beta up and carry it past Gamma.
        let start = editors.windows[0].tabs_state.rects[&beta].center();
        let past_gamma = editors.windows[0].tabs_state.rects[&gamma].right() + 20.0;
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(egui::pos2(past_gamma, start.y))],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        // Alpha's acknowledgement lands mid-drag: it is reaped before
        // the drop, shifting every later index by one.
        editors.saved(
            request,
            alpha,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(3),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![egui::Event::PointerMoved(egui::pos2(past_gamma, start.y))],
        );
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![egui::Event::PointerButton {
                pos: egui::pos2(past_gamma, start.y),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(
            editors.windows[0].tabs,
            [gamma, beta],
            "Beta (not Gamma, and no panic) took the drop place"
        );
        assert_eq!(editors.windows[0].selected, Some(beta));
    }

    #[test]
    fn prepare_exit_prompts_each_dirty_tab_and_a_failed_save_aborts() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(111);
        // Inventory scripts both: an object script's save also needs
        // its running reply before Save enables.
        let beta = target(112);
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        doc_mut(&mut editors, alpha).source.push_str("// alpha draft\n");
        doc_mut(&mut editors, beta).source.push_str("// beta draft\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!editors.prepare_exit());
        assert!(editors.windows[0].closing, "the exit close carries from tab to tab");
        assert_eq!(editors.windows[0].selected, Some(alpha));
        assert!(doc(&editors, alpha).close_prompt);
        // Discard Alpha: Beta is prompted next without prepare_exit again.
        settle_settings(&ctx, &mut editors, &mut settings);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("script-discard")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.len(), 1);
        assert!(doc(&editors, beta).close_prompt, "Beta prompted automatically");
        assert_eq!(editors.windows[0].selected, Some(beta));
        // Saving Beta from the prompt and failing keeps it, banner and
        // all, and stops the close operation.
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center_last(&out, aurora_i18n::tr!("common-save")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        let request = doc(&editors, beta).saving.as_ref().expect("save in flight").request;
        editors.saved(request, beta, &Err("offline".into()));
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.documents.len(), 1, "the tab stayed open");
        assert!(doc(&editors, beta).dirty());
        assert_eq!(doc(&editors, beta).status, "offline", "its error banner word");
        assert!(!editors.windows[0].closing, "the close operation aborted");
    }

    #[test]
    fn a_close_waiting_on_a_save_stops_when_the_save_fails_to_compile() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(114);
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        doc_mut(&mut editors, alpha).source.push_str("// alpha draft\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        // Save pressed first, the close only afterwards: the close waits
        // on the in-flight save instead of prompting.
        assert!(doc_mut(&mut editors, alpha).save().is_some(), "save dispatched");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!editors.prepare_exit(), "the close waits for the save");
        assert!(doc(&editors, alpha).close_prompt);
        let request = doc(&editors, alpha).saving.as_ref().expect("save in flight").request;
        editors.saved(
            request,
            alpha,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(115),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        assert!(!doc(&editors, alpha).dirty(), "the saved source is the new baseline");
        assert!(!editors.prepare_exit(), "the failed compile stops the close");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows.iter().all(|w| !w.closing), "the close operation aborted");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.prepare_exit(), "a deliberate close of the clean, failed document works");
    }

    #[test]
    fn a_window_close_waiting_on_a_save_stops_when_the_save_fails_to_compile() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(116);
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        doc_mut(&mut editors, alpha).source.push_str("// alpha draft\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        // Save pressed first; the window's own close button is pressed
        // while the save is still in flight (no prepare_exit involved).
        assert!(doc_mut(&mut editors, alpha).save().is_some(), "save dispatched");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.windows[0].closing = true;
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows[0].closing, "the close waits for the save");
        let request = doc(&editors, alpha).saving.as_ref().expect("save in flight").request;
        editors.saved(
            request,
            alpha,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(117),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        assert!(!doc(&editors, alpha).dirty(), "the saved source is the new baseline");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!editors.windows[0].closing, "the failed compile stopped the window close");
        assert!(!doc(&editors, alpha).closed, "the tab stayed open for correction");
    }

    #[test]
    fn cancelling_an_exit_prompt_stops_every_window_close() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(113);
        let beta = target(114);
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        editors.detach_tab(&ctx, beta, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "Beta has its own window");
        doc_mut(&mut editors, alpha).source.push_str("// alpha draft\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(!editors.prepare_exit());
        assert!(editors.windows.iter().all(|w| w.closing), "the exit arms every window");
        settle_settings(&ctx, &mut editors, &mut settings);
        let out = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        click_at(
            &ctx,
            &mut editors,
            &mut settings,
            text_center(&out, aurora_i18n::tr!("common-cancel")),
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.windows.iter().all(|w| !w.closing), "cancel stops every window's close");
        assert_eq!(editors.windows.len(), 2, "no window closed over its clean tabs");
        assert_eq!(
            editors.windows[1].tabs,
            [beta],
            "the clean detached tab survived the cancelled exit"
        );
        assert!(doc(&editors, alpha).dirty(), "the prompted draft is still open");
    }

    #[test]
    fn reaping_an_earlier_window_mid_drag_drops_the_drag() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(231);
        let beta = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(232),
        };
        let gamma = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(233),
        };
        for (target, name) in [(alpha, "Alpha"), (beta, "Beta"), (gamma, "Gamma")] {
            open_loaded(&mut editors, target, name, "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.detach_tab(&ctx, beta, None);
        editors.detach_tab(&ctx, gamma, None);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 3, "three windows: Alpha, Beta, Gamma");
        // A drag in flight from Beta's window (index 1), as document_tabs left it.
        editors.drag_tab = Some(view::TabDrag {
            target: beta,
            grab_dx: 10.0,
            grab_dy: 5.0,
            width: 80.0,
            from: 0,
            from_window: 1,
            from_right: false,
            viewport: egui::ViewportId::ROOT,
            insert_at: 0,
            torn_off: false,
            over_window: Some(1),
            name: "Beta".into(),
            dirty: false,
            lua: false,
        });
        // Alpha's window empties (a background save-close landing):
        // every later window shifts down an index.
        editors.request_close(alpha);
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(editors.drag_tab.is_none(), "the drag was dropped when its source index went stale");
        assert_eq!(editors.windows.len(), 2);
        assert_eq!(editors.windows[0].tabs, [beta], "Beta kept its window");
        assert_eq!(editors.windows[1].tabs, [gamma], "Gamma kept its window");
        // Releasing the pointer afterwards detaches nothing.
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![
                egui::Event::PointerMoved(egui::pos2(200.0, 200.0)),
                egui::Event::PointerButton {
                    pos: egui::pos2(200.0, 200.0),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows.len(), 2, "the stale drag did not detach Beta on release");
        assert_eq!(editors.windows[0].tabs, [beta]);
    }

    #[test]
    fn a_drag_begun_outside_the_viewer_resolves_in_its_own_viewport() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(341);
        let beta = target(342);
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        // The window stands outside the viewer: its bar drew in its
        // own viewport, and the press began there.
        let outside = egui::ViewportId(egui::Id::unique("script_window_outside"));
        editors.windows[0].tabs_state.os_viewport = outside;
        let bar = editors.windows[0].tabs_state.bar_rect.expect("tab bar");
        let beta_rect = editors.windows[0].tabs_state.rects[&beta];
        editors.drag_tab = Some(view::TabDrag {
            target: beta,
            grab_dx: 10.0,
            grab_dy: 5.0,
            width: beta_rect.width(),
            from: 1,
            from_window: 0,
            from_right: false,
            viewport: outside,
            insert_at: 1,
            torn_off: false,
            over_window: Some(0),
            name: "Beta".into(),
            dirty: false,
            lua: false,
        });
        let frame_in = |pos: egui::Pos2, pressed: bool| {
            let mut viewports = egui::RawInput::default().viewports;
            viewports.insert(outside, egui::ViewportInfo::default());
            let input = egui::RawInput {
                viewport_id: outside,
                viewports,
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |_| {}));
        };
        // Button held in the outside viewport (the viewer's own
        // input sees no pointer): the drag must survive resolution,
        // not be dropped where the viewer's pass reads it.
        frame_in(beta_rect.center(), true);
        editors.resolve_tab_drop(&ctx);
        assert!(editors.drag_tab.is_some(), "the held drag was not dropped");
        assert_eq!(editors.windows[0].tabs, [alpha, beta], "nothing moved yet");
        // Released over the bar's left end, still in its viewport:
        // Beta takes the first place.
        let release = egui::pos2(bar.left() - 20.0, bar.center().y);
        frame_in(release, false);
        editors.resolve_tab_drop(&ctx);
        assert!(editors.drag_tab.is_none(), "the drag resolved on release");
        assert_eq!(editors.windows[0].tabs, [beta, alpha], "Beta reordered to the front");
    }

    #[test]
    fn a_drag_from_a_reaped_window_drops_instead_of_panicking() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let alpha = target(115);
        let beta = target(116);
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        open_loaded(&mut editors, beta, "Beta", "default {}\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.drag_tab = Some(view::TabDrag {
            target: beta,
            grab_dx: 0.0,
            grab_dy: 0.0,
            width: 80.0,
            from: 0,
            from_window: 99,
            viewport: egui::ViewportId::ROOT,
            insert_at: 0,
            torn_off: false,
            over_window: None,
            name: "Beta".into(),
            dirty: false,
            lua: false,
            from_right: false,
        });
        editors.resolve_tab_drop(&ctx);
        assert!(editors.drag_tab.is_none(), "the stale drag is dropped");
        assert_eq!(editors.windows[0].tabs, [alpha, beta], "the tabs did not move");
    }

    #[test]
    fn a_background_file_open_lands_on_its_hidden_tab() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let first = target(121);
        let second = ScriptTarget {
            object: Uuid::from_u128(8),
            item: Uuid::from_u128(122),
        };
        open_loaded(&mut editors, first, "First", "original\n");
        open_loaded(&mut editors, second, "Second", "other\n");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert_eq!(editors.windows[0].selected, Some(second));
        // A file job finishes for the hidden tab (its snapshot still
        // matches its source): the result lands there, selection and
        // keyboard stay with the shown tab.
        doc_mut(&mut editors, first).tools.file_snapshot = doc(&editors, first).source.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        doc_mut(&mut editors, first).tools.file_job = Some(super::files::Job(rx));
        tx.send(super::files::Done::Opened("// from file\ndefault {}\n".into()))
            .expect("send");
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(doc(&editors, first).source.starts_with("// from file"), "landed on its own tab");
        assert_eq!(doc(&editors, second).source, "other\n");
        assert_eq!(editors.windows[0].selected, Some(second));
        assert!(ctx.memory(|m| m.has_focus(source_id(second))), "no focus stolen");
    }

    #[test]
    fn wheel_scrolls_overflowing_tabs_without_changing_selection() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        for n in 0..12 {
            let target = ScriptTarget {
                object: Uuid::from_u128(20 + n),
                item: Uuid::from_u128(100 + n),
            };
            open_loaded(&mut editors, target, &format!("A very long script name {n}"), "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        let selected = editors.windows[0].selected;
        let before = editors.windows[0].tabs_state.scroll;
        let pointer = editors.windows[0].tabs_state.bar_rect.expect("tab bar").center();
        frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, 200.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                },
            ],
        )
        .textures_delta
        .clear();
        assert!(editors.windows[0].tabs_state.scroll < before);
        assert_eq!(editors.windows[0].selected, selected);
    }

    #[test]
    fn the_selected_tab_stays_reachable_when_the_bar_overflows() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let mut targets = Vec::new();
        for n in 0..12 {
            let target = ScriptTarget {
                object: Uuid::from_u128(20 + n),
                item: Uuid::from_u128(100 + n),
            };
            targets.push(target);
            open_loaded(&mut editors, target, &format!("A very long script name {n}"), "default {}\n");
        }
        settle_settings(&ctx, &mut editors, &mut settings);
        let bar = editors.windows[0].tabs_state.bar_rect.expect("tab bar");
        let visible = |editors: &Editors, target: ScriptTarget| {
            let rect = editors.windows[0].tabs_state.rects[&target];
            rect.left() >= bar.left() - 0.5 && rect.right() <= bar.right() + 0.5
        };
        assert!(
            visible(&editors, targets[11]),
            "the last tab is in view: {:?}",
            editors.windows[0].tabs_state.rects[&targets[11]]
        );
        assert!(
            editors
                .open(targets[0], "A very long script name 0".into(), true, true, 0)
                .is_none()
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(visible(&editors, targets[0]), "the first tab is back in view");
        assert!(
            editors
                .open(targets[11], "A very long script name 11".into(), true, true, 0)
                .is_none()
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        assert!(visible(&editors, targets[11]), "and forward again");
    }

    #[test]
    fn load_and_save_replies_are_scoped_to_the_request_and_document() {
        let mut editors = Editors::default();
        let target = target(1);
        let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(Uuid::new_v4(), target, Ok("stale".into()));
        assert!(editors.documents[0].source.is_empty());
        editors.loaded(request, target, Ok("original".into()));
        editors.documents[0].source = "edited".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save") else {
            panic!("save action")
        };
        assert!(!editors.saved(
            Uuid::new_v4(),
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(3),
                compiled: true,
                checked: true,
                errors: vec![]
            })
        ));
        assert!(editors.documents[0].dirty());
        editors.saved(request, target, &Err("offline".into()));
        assert!(editors.documents[0].dirty());
        assert!(editors.documents[0].can_save());
    }

    #[test]
    fn compiler_errors_keep_the_editor_open_but_track_the_saved_source() {
        let mut editors = Editors::default();
        let target = target(1);
        let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("original".into()));
        editors.documents[0].source = "invalid source".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save script") else {
            panic!("save action")
        };
        editors.documents[0].close_after_save = true;
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(3),
                compiled: false,
                checked: true,
                errors: vec!["(1, 1) Syntax error".into()],
            }),
        );
        let e = &editors.documents[0];
        assert!(!e.dirty());
        assert!(!e.closed);
        assert_eq!(e.errors, ["(1, 1) Syntax error"]);
        assert!(e.can_save());
    }

    #[test]
    fn compile_errors_and_the_save_word_reach_the_console() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let target = target(1);
        let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("original".into()));
        editors.documents[0].source = "invalid source".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save script") else {
            panic!("save action")
        };
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(3),
                compiled: false,
                checked: true,
                errors: vec!["(1, 1) Syntax error".into(), "2: Second error".into()],
            }),
        );
        // The errors are queued for the console with their lines.
        let pending: Vec<(&str, Option<usize>)> = editors.documents[0]
            .output_pending
            .iter()
            .filter(|(_, _, _, line, _, _)| line.is_some())
            .map(|(_, text, _, line, _, _)| (text.as_str(), *line))
            .collect();
        assert_eq!(pending, [("(1, 1) Syntax error", Some(1)), ("2: Second error", Some(2))]);
        // After a frame they are in the store, target on them, beside
        // the save's own failure word.
        settle_settings(&ctx, &mut editors, &mut settings);
        let texts: Vec<&str> = editors.console_lines.iter().map(|line| line.text.as_str()).collect();
        assert!(texts.contains(&"(1, 1) Syntax error"), "the first error: {texts:?}");
        assert!(texts.contains(&"2: Second error"), "the second error: {texts:?}");
        assert!(
            texts.contains(&aurora_i18n::tr!("script-saved-compile-failed")),
            "the save word too: {texts:?}"
        );
        let first = editors
            .console_lines
            .iter()
            .find(|line| line.text == "(1, 1) Syntax error")
            .expect("the first error in the console");
        assert_eq!(first.target, Some(target));
        assert_eq!(first.line, Some(1));
        assert!(first.error);
    }

    #[test]
    fn console_from_reads_each_world_line_once() {
        let mut editors = Editors::default();
        let door = ScriptTarget {
            object: Uuid::from_u128(77),
            item: Uuid::from_u128(5),
        };
        open_loaded(&mut editors, door, "Door", "default {}\n");
        let other = Uuid::from_u128(78);
        let now = std::time::SystemTime::now();
        let line = |at: std::time::SystemTime, from: &str, text: &str, kind, source| crate::world::ChatLine {
            time: at,
            from: from.into(),
            text: text.into(),
            kind,
            source,
            origin: crate::world::Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let mut lines = std::collections::VecDeque::new();
        lines.push_back((
            1,
            line(
                now,
                "Door",
                "hello owner",
                crate::world::ChatKind::Object(aurora_net::ChatType::OwnerSay),
                door.object,
            ),
        ));
        lines.push_back((
            2,
            line(
                now + std::time::Duration::from_secs(1),
                "Other door",
                "Script run-time error",
                crate::world::ChatKind::Object(aurora_net::ChatType::Debug),
                other,
            ),
        ));
        editors.console_from(&lines);
        editors.console_from(&lines);
        assert_eq!(editors.console_lines.len(), 2, "each line read once");
        let first = &editors.console_lines[0];
        assert_eq!(first.target, None, "a world line names only its object, not a script");
        assert_eq!(first.object, door.object);
        assert!(!first.error);
        let second = &editors.console_lines[1];
        assert_eq!(second.object, other);
        assert!(second.error, "a run-time error");
        assert_eq!(second.target, None, "no open script of that object");
    }

    #[test]
    fn console_from_keeps_lines_stamped_at_the_same_time() {
        let mut editors = Editors::default();
        let now = std::time::SystemTime::now();
        let line = |text: &str| crate::world::ChatLine {
            time: now,
            from: "Door".into(),
            text: text.into(),
            kind: crate::world::ChatKind::Object(aurora_net::ChatType::OwnerSay),
            source: Uuid::from_u128(77),
            origin: crate::world::Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let mut lines = std::collections::VecDeque::new();
        lines.push_back((1, line("one")));
        lines.push_back((2, line("two")));
        editors.console_from(&lines);
        editors.console_from(&lines);
        assert_eq!(
            editors.console_lines.len(),
            2,
            "both same-stamp lines kept, each read once: {:?}",
            editors.console_lines.iter().map(|e| e.text.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn disconnected_clears_console_history_and_pending_rows() {
        let mut editors = Editors::default();
        let alpha = target(331);
        open_loaded(&mut editors, alpha, "Alpha", "default {}\n");
        doc_mut(&mut editors, alpha).source.push_str("// draft\n");
        let now = std::time::SystemTime::now();
        doc_mut(&mut editors, alpha)
            .output_pending
            .push((now, "pending".into(), false, None, 0, false));
        editors.push_console(ConsoleEntry {
            time: now,
            from: "Alpha".into(),
            text: "spoken".into(),
            error: false,
            target: Some(alpha),
            line: None,
            column: 0,
            processed: false,
            object: alpha.object,
        });
        editors.console_seen = Some(7);
        editors.disconnected();
        assert!(editors.console_lines.is_empty(), "the console history went with the session");
        assert_eq!(editors.console_seen, None, "the ingestion cursor reset for the next login");
        assert!(doc(&editors, alpha).output_pending.is_empty(), "pending rows cleared");
        assert!(
            editors.documents.iter().any(|e| e.target == alpha),
            "the dirty draft itself is kept"
        );
    }

    #[test]
    fn a_world_object_message_reaches_the_editor_console() {
        // The in-world feed: a message routed into the script-debug
        // console buffer, then ingested the way show_scripts does.
        let agent = Uuid::from_u128(1);
        let object = Uuid::from_u128(2);
        let mut messages = crate::world::script_debug::Messages::default();
        let message = aurora_net::ChatMessage {
            from_name: "Object".into(),
            source_id: object,
            owner_id: agent,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "hello owner".into(),
        };
        messages.route(&message, agent, std::time::Instant::now());
        assert_eq!(messages.console.len(), 1, "the line is kept for the console");
        let mut editors = Editors::default();
        editors.console_from(&messages.console);
        assert_eq!(editors.console_lines.len(), 1);
        let entry = &editors.console_lines[0];
        assert_eq!(entry.text, "hello owner");
        assert_eq!(entry.object, object);
        assert_eq!(entry.target, None, "object-only output is not navigable");
    }

    #[test]
    fn console_splitter_drag_up_grows_the_console() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let target = target(1);
        open_loaded(&mut editors, target, "Splitter", "default {}\n");
        editors.console_panel.open = true;
        settle_settings(&ctx, &mut editors, &mut settings);
        settle_settings(&ctx, &mut editors, &mut settings);
        let splitter = || {
            ctx.read_response(source_id(target).with("script_console_splitter"))
                .expect("the console splitter")
                .rect
        };
        let rect = splitter();
        assert!(
            editors.console_panel.rect.is_some_and(|panel| panel.top() > rect.top()),
            "the panel hangs below its handle"
        );
        fn drag_splitter(ctx: &egui::Context, editors: &mut Editors, settings: &mut settings::ScriptSettings, from: egui::Pos2, by: f32) {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let to = from + egui::vec2(0.0, by);
            frame_settings(
                ctx,
                editors,
                settings,
                vec![egui::Event::PointerMoved(from + egui::vec2(0.0, -3.0))],
            );
            frame_settings(ctx, editors, settings, vec![egui::Event::PointerMoved(from), button(from, true)]);
            frame_settings(
                ctx,
                editors,
                settings,
                vec![egui::Event::PointerMoved(from + egui::vec2(0.0, by / 2.0))],
            );
            frame_settings(ctx, editors, settings, vec![egui::Event::PointerMoved(to)]);
            frame_settings(ctx, editors, settings, vec![button(to, false)]);
        }
        let before = settings.console_height_px();
        let win_before = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).expect("window");
        let src_before = doc(&editors, target).tools.source_rect.expect("source");
        drag_splitter(&ctx, &mut editors, &mut settings, rect.center(), -40.0);
        assert!(
            settings.console_height_px() > before + 30.0,
            "dragging up grew it: {before} -> {}",
            settings.console_height_px()
        );
        settle_settings(&ctx, &mut editors, &mut settings);
        // The growth came out of the source, not out of the window:
        // a window that is not full-height must not extend at the
        // bottom while its console grows.
        let win_after = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).expect("window");
        let src_after = doc(&editors, target).tools.source_rect.expect("source");
        assert_eq!(win_after, win_before, "dragging the splitter grew the window");
        assert!(
            src_after.height() < src_before.height() - 25.0,
            "the source gave up the height: {} -> {}",
            src_before.height(),
            src_after.height()
        );
        let grown = settings.console_height_px();
        settle_settings(&ctx, &mut editors, &mut settings);
        drag_splitter(&ctx, &mut editors, &mut settings, splitter().center(), 30.0);
        assert!(
            settings.console_height_px() < grown - 20.0,
            "dragging down shrank it: {grown} -> {}",
            settings.console_height_px()
        );
    }

    #[test]
    fn opening_the_console_does_not_grow_the_window() {
        // Opening the console takes its height out of the source:
        // the window keeps its rect and the source its top, at
        // every window height.
        for size in [
            Vec2::new(660.0, 520.0),
            Vec2::new(660.0, 380.0),
            Vec2::new(660.0, 300.0),
            Vec2::new(660.0, 260.0),
        ] {
            let ctx = egui::Context::default();
            let mut editors = Editors::default();
            let mut settings = settings::ScriptSettings::default();
            let target = target(41);
            let source = (0..80).map(|n| format!("    llSay(0, \"line {n}\");\n")).collect::<String>();
            open_loaded(&mut editors, target, "Console window", &source);
            // The console opens by default now; start closed so
            // opening it below is the move under test.
            editors.console_panel.open = false;
            super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(100.0, 100.0), size);
            settle_settings(&ctx, &mut editors, &mut settings);
            let win0 = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).expect("window closed");
            let src0 = doc(&editors, target).tools.source_rect.expect("source closed");
            editors.demo_console();
            settle_settings(&ctx, &mut editors, &mut settings);
            let win1 = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).expect("window open");
            let src1 = doc(&editors, target).tools.source_rect.expect("source open");
            assert_eq!(win1, win0, "opening the console grew the {size:?} window");
            assert_eq!(
                src1.top(),
                src0.top(),
                "opening the console moved the source in the {size:?} window"
            );
            assert!(src1.bottom() < src0.bottom(), "the console took its height from the source");
        }
    }

    #[test]
    fn opening_the_console_leaves_no_gap_below_the_status_bar() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let target = target(41);
        let source = (0..80).map(|n| format!("    llSay(0, \"line {n}\");\n")).collect::<String>();
        open_loaded(&mut editors, target, "Console window", &source);
        // The console opens by default now; close it here so the
        // toggle click below is the opening under test.
        editors.console_panel.open = false;
        super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(100.0, 100.0), Vec2::new(660.0, 520.0));
        settle_settings(&ctx, &mut editors, &mut settings);
        let win0 = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).expect("window closed");
        let src0 = doc(&editors, target).tools.source_rect.expect("source closed");
        let footer0 = doc(&editors, target).tools.footer_height;
        let gap_closed = win0.bottom() - (src0.bottom() + footer0);
        // Activate it the way the human does: click the status bar's
        // console toggle (the flip lands mid-frame, in the footer).
        let output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        let glyph = crate::ui::icons::global("layout-bottombar-filled").map(|t| t.id());
        fn find_icon(shape: &egui::Shape, texture: Option<egui::TextureId>) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Mesh(mesh) if Some(mesh.texture_id) == texture => Some(mesh.calc_bounds().center()),
                // Without the filled icon loaded the bare button
                // paints its name as text.
                egui::Shape::Text(t) if t.galley.job.text == "layout-bottombar-filled" => Some(t.pos + t.galley.size() / 2.0),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find_icon(s, texture)),
                _ => None,
            }
        }
        let toggle = output
            .shapes
            .iter()
            .find_map(|s| find_icon(&s.shape, glyph))
            .expect("console toggle in the status bar");
        click_at(&ctx, &mut editors, &mut settings, toggle);
        assert!(editors.console_panel.open, "the toggle opened the console");
        let mut rects = Vec::new();
        for _ in 0..3 {
            frame_settings(&ctx, &mut editors, &mut settings, vec![]);
            rects.push(ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).expect("window open"));
        }
        let win1 = *rects.last().expect("frames");
        let console_rect = editors.console_panel.rect.expect("console panel");
        let footer1 = doc(&editors, target).tools.footer_height;
        let gap_open = win1.bottom() - (console_rect.bottom() + footer1);
        let src1 = doc(&editors, target).tools.source_rect.expect("source open");
        // Same opening, but preset before the frames (the demo path):
        editors.console_panel.open = false;
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.console_panel.open = true;
        settle_settings(&ctx, &mut editors, &mut settings);
        let win2 = ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW_ID))).expect("window preset");
        let console2 = editors.console_panel.rect.expect("console panel preset");
        let src2 = doc(&editors, target).tools.source_rect.expect("source preset");
        let gap_preset = win2.bottom() - (console2.bottom() + footer1);
        assert!(
            rects.iter().all(|r| r.top() == win0.top() && r.bottom() == win0.bottom()) && gap_open <= gap_closed + 2.0,
            "activation changed the window height or left a gap: {win0:?} -> {rects:?} (gap closed {gap_closed} open {gap_open} preset {gap_preset}, footer {footer0}->{footer1}, src1 {src1:?} src2 {src2:?}, console_h {}, win2 {win2:?} console2 {console2:?})",
            settings.console_height_px()
        );
    }

    #[test]
    fn a_console_error_opens_at_the_line_the_compiler_counted() {
        // The compiler counts lines from 1; the LSL gutter counts
        // from 0. A "(10, ...)" error is on the tenth line (index 9),
        // where the gutter says 9.
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let target = target(48);
        let source = "default\n{\n    state_entry()\n    {\n        llSay(0, \"Hello, Avatar!\");\n    }\n\n    touch_start(integer total_number)\n    {\n        llSay(0, \"Touched.\");fafa\n    }\n}\n";
        open_loaded(&mut editors, target, "Gate", source);
        let mut settings = settings::ScriptSettings::default();
        settle_settings(&ctx, &mut editors, &mut settings);
        editors.apply_console_pick(&ctx, Some(view::ConsolePick::OpenAt(target, Some(10), 0, false)));
        frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        let want: usize = source.lines().take(9).map(|l| l.chars().count() + 1).sum();
        assert_eq!(
            editing::cursor(&ctx, source_id(target)).primary.index.0,
            want,
            "the caret lands at the start of the tenth line"
        );
    }

    #[test]
    fn reopening_a_script_keeps_the_target_it_was_saved_with() {
        let mut editors = Editors::default();
        let slua = target(1);
        let request = editors.open(slua, "SLua".into(), true, true, 1).expect("load");
        editors.loaded(request, slua, Ok("ll.Say(0, 'hi')".into()));
        assert_eq!(editors.documents[0].compile, CompileTarget::Luau, "an SLua item opens as Lua");
        let lsl = target(3);
        let request = editors.open(lsl, "LSL".into(), true, true, 0).expect("load");
        editors.loaded(request, lsl, Ok("default {}".into()));
        editors.documents[1].compile = CompileTarget::Lsl2;
        let Some(Action::Save { request, options, .. }) = editors.documents[1].save() else {
            panic!("save action")
        };
        assert_eq!(options.compile, CompileTarget::Lsl2);
        editors.saved(
            request,
            lsl,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(4),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        // raised, not created again: the item's flags do not reset the choice
        assert!(editors.open(lsl, "LSL".into(), true, true, 0).is_none());
        assert_eq!(editors.documents[1].compile, CompileTarget::Lsl2);
        assert!(!editors.documents[1].dirty());
        // an object's script: the running reply wins over the item
        let object = ScriptTarget {
            object: Uuid::from_u128(2),
            ..slua
        };
        editors.open(object, "LSL on Luau".into(), true, true, 0);
        assert_eq!(editors.documents[2].compile, CompileTarget::Mono);
        editors.running(object, true, Some(CompileTarget::LslLuau));
        editors.open(object, "LSL on Luau".into(), true, true, 0);
        assert_eq!(editors.documents[2].compile, CompileTarget::LslLuau);
    }

    #[test]
    fn a_mono_line_does_not_move_lsl_on_lua_off_luau() {
        let target = target(80);
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        let mut settings = settings::ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        let e = &mut editors.documents[0];
        e.processor_settings = settings.clone();
        e.compile = CompileTarget::LslLuau;
        e.source = "//mono\ndefault { state_entry() { llOwnerSay(\"hi\"); } }".into();
        assert!(e.save().is_none(), "preprocessed first");
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut saved = None;
        while std::time::Instant::now() < until && saved.is_none() {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                actions = editors.show(ui.ctx(), &p, &mut settings, &mut crate::ui::color_picker::Preferences::default())
            });
            output.textures_delta.clear();
            saved = actions.into_iter().find_map(|action| match action {
                Action::Save { options, .. } => Some(options.compile),
                _ => None,
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(saved, Some(CompileTarget::LslLuau));
        assert_eq!(editors.documents[0].compile, CompileTarget::LslLuau);
    }

    #[test]
    fn same_item_uuid_in_inventory_and_object_has_independent_editors_and_exit_guard() {
        let mut editors = Editors::default();
        let inventory = target(1);
        let object = ScriptTarget {
            object: Uuid::from_u128(2),
            ..inventory
        };
        for target in [inventory, object] {
            let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
            editors.loaded(request, target, Ok("original".into()));
        }
        editors.running(object, false, Some(CompileTarget::Lsl2));
        editors.documents[0].source = "inventory edit".into();
        editors.documents[1].source = "object edit".into();
        assert!(editors.open(inventory, "Again".into(), true, true, 0).is_none());
        assert_eq!(editors.documents.len(), 2);
        assert!(!editors.prepare_exit());
        // One prompt at a time, on the first unsaved tab (shown).
        assert!(editors.documents[0].close_prompt);
        assert!(!editors.documents[1].close_prompt);
        assert_eq!(editors.windows[0].selected, Some(inventory));
        let Action::Save { request, .. } = editors.documents[0].save().expect("save inventory") else {
            panic!("save action")
        };
        editors.saved(
            request,
            inventory,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(4),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        assert!(!editors.documents[0].dirty());
        assert!(editors.documents[1].dirty());
        assert_eq!(editors.documents[1].compile, CompileTarget::Lsl2);
    }

    #[test]
    fn disconnect_keeps_unsaved_source_and_rejects_the_previous_sessions_reply() {
        let mut editors = Editors::default();
        let target = target(1);
        let request = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("original".into()));
        editors.documents[0].source = "unsaved".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save") else {
            panic!("save action")
        };
        editors.disconnected();
        assert_eq!(editors.documents[0].source, "unsaved");
        assert!(editors.documents[0].dirty());
        assert!(!editors.documents[0].can_save());
        assert!(!editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(3),
                compiled: true,
                checked: true,
                errors: vec![]
            })
        ));
    }

    fn strip_word_count(output: &egui::FullOutput, word: &str) -> usize {
        output
            .shapes
            .iter()
            .filter(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.job.text == word))
            .count()
    }

    fn strip_word_top(output: &egui::FullOutput, word: &str) -> Option<f32> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.job.text == word => Some(t.pos.y),
            _ => None,
        })
    }

    #[test]
    fn status_words_ride_over_the_source_without_moving_it() {
        let ctx = egui::Context::default();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = Editors::default();
        // Closed, so the failed edit's word is counted on the strip
        // alone, not also as a console line.
        editors.console_panel.open = false;
        let target = target(41);
        let request = editors.open(target, "Strip".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default {}\n".into()));
        let mut settings = settings::ScriptSettings::default();
        let mut output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let laid_out = editors.documents[0].tools.source_rect.expect("source frame");
        assert_eq!(strip_word_count(&output, aurora_i18n::tr!("script-saved")), 0);

        // A failed selection edit: the word appears once, over the source
        // top, and the laid-out source rect does not move.
        ctx.data_mut(|d| d.insert_temp(source_id(target).with("selection_error"), true));
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let edit_failed = aurora_i18n::tr!("script-selection-edit-failed").to_string();
        assert_eq!(strip_word_count(&output, &edit_failed), 1, "the failed edit is shown once");
        assert!(
            strip_word_top(&output, &edit_failed).expect("word painted") < laid_out.top() + 60.0,
            "the word rides over the source top, not under it"
        );
        assert_eq!(editors.documents[0].tools.source_rect, Some(laid_out), "the source did not move");

        // Putting the strip away hides the word; the source still does not move.
        let texture = crate::ui::icons::global("x").expect("close glyph").id();
        let cross = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture && laid_out.contains(mesh.calc_bounds().center()) => {
                    Some(mesh.calc_bounds().center())
                }
                _ => None,
            })
            .expect("the strip's cross is over the source");
        for events in [
            vec![
                egui::Event::PointerMoved(cross),
                egui::Event::PointerButton {
                    pos: cross,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: cross,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            output = frame_settings(&ctx, &mut editors, &mut settings, events);
        }
        assert_eq!(strip_word_count(&output, &edit_failed), 0, "put away means hidden");
        assert_eq!(editors.documents[0].tools.source_rect, Some(laid_out));

        // A save the server refuses replaces the put-away word, once.
        editors.documents[0].source = "changed".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save") else {
            panic!("save action")
        };
        editors.saved(request, target, &Err("the server refused it".into()));
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        assert_eq!(strip_word_count(&output, "the server refused it"), 1);
        assert_eq!(strip_word_count(&output, &edit_failed), 0, "one word at a time");
        assert_eq!(editors.documents[0].tools.source_rect, Some(laid_out));

        // A file failure arriving over the job channel lands in the same strip.
        let (sender, receiver) = std::sync::mpsc::channel();
        editors.documents[0].tools.file_job = Some(files::Job(receiver));
        sender.send(files::Done::Failed("could not write the file".into())).expect("send");
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        assert_eq!(strip_word_count(&output, "could not write the file"), 1);
        assert_eq!(strip_word_count(&output, "the server refused it"), 0);

        // A successful save is a word in the strip too, in place of the failure.
        editors.documents[0].source = "changed again".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save") else {
            panic!("save action")
        };
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(42),
                compiled: true,
                checked: true,
                errors: vec![],
            }),
        );
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        assert_eq!(strip_word_count(&output, aurora_i18n::tr!("script-saved")), 1);
        assert_eq!(strip_word_count(&output, "could not write the file"), 0);
        assert_eq!(editors.documents[0].tools.source_rect, Some(laid_out));

        // A compile failure: its word in the strip and the diagnostic
        // line itself under it, each once, over the source top.
        editors.documents[0].source = "zero()\nstring broken;\nthird()\nfourth()\n".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save") else {
            panic!("save action")
        };
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(43),
                compiled: false,
                checked: true,
                errors: vec!["(3, 3) Syntax error".into()],
            }),
        );
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let compile_failed = aurora_i18n::tr!("script-saved-compile-failed").to_string();
        assert_eq!(strip_word_count(&output, &compile_failed), 1);
        assert_eq!(
            strip_word_count(&output, "Syntax error"),
            1,
            "the readable message rides in the strip"
        );
        assert_eq!(
            strip_word_count(&output, &aurora_i18n::tr!("script-top-diag-location", line = 3i64, column = 3i64)),
            1,
            "its place rides muted beside it"
        );
        assert_eq!(
            strip_word_count(&output, "(3, 3) Syntax error"),
            0,
            "the raw compiler line does not show"
        );
        let word_top = strip_word_top(&output, &compile_failed).expect("word painted");
        let diag_top = strip_word_top(&output, "Syntax error").expect("diagnostic painted");
        assert!(word_top < laid_out.top() + 60.0, "the compile word rides over the source top");
        assert!(
            diag_top > word_top && diag_top < laid_out.top() + 120.0,
            "the diagnostic sits under the word, still over the source"
        );
        assert_eq!(
            editors.documents[0].tools.source_rect,
            Some(laid_out),
            "diagnostics in the strip do not move the source"
        );
        // The word is centred on its row's middle line, with its icon.
        let word_center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == compile_failed => Some(t.pos.y + t.galley.size().y / 2.0),
                _ => None,
            })
            .expect("word painted");
        let alert = crate::ui::icons::global("alert-triangle-filled").expect("alert glyph").id();
        let icon_center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == alert && mesh.calc_bounds().center().y < laid_out.top() + 60.0 => {
                    Some(mesh.calc_bounds().center().y)
                }
                _ => None,
            })
            .expect("row icon painted");
        assert!(
            (word_center - icon_center).abs() < 3.0,
            "word {word_center} and icon {icon_center} share the middle line"
        );
        // Clicking the diagnostic lands the caret on its line. A known
        // caret first, so a click landing in the source under the strip
        // (instead of on the diagnostic) cannot pass this.
        editing::select(&ctx, source_id(target), 5..5, true);
        output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        let diag_center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Syntax error" => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
            .expect("diagnostic painted");
        for events in [
            vec![
                egui::Event::PointerMoved(diag_center),
                egui::Event::PointerButton {
                    pos: diag_center,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: diag_center,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events).textures_delta.clear();
        }
        // Line 3 (index 2) at column 3: after "zero()\n" (7) and
        // "string broken;\n" (15), three characters in.
        assert_eq!(
            editing::cursor(&ctx, source_id(target)).primary.index.0,
            25,
            "clicking the diagnostic lands the caret exactly on its place"
        );

        // A diagnostic with no place in it only hovers: the click goes
        // through to the source under the strip instead.
        editors.documents[0].errors = vec!["no place in this one".into()];
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        assert_eq!(strip_word_count(&output, "no place in this one"), 1);
        let diag_center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == "no place in this one" => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
            .expect("locationless diagnostic painted");
        editing::select(&ctx, source_id(target), 0..0, true);
        for events in [
            vec![
                egui::Event::PointerMoved(diag_center),
                egui::Event::PointerButton {
                    pos: diag_center,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: diag_center,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events).textures_delta.clear();
        }
        assert!(
            editing::cursor(&ctx, source_id(target)).primary.index.0 > 0,
            "the click reached the source under the locationless row"
        );

        // Under the pointer the panel goes half clear, so the source
        // behind it shows through; away from it, it is opaque again.
        editors.documents[0].errors = vec!["(3, 3) Syntax error".into()];
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let diag_center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Syntax error" => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
            .expect("diagnostic painted");
        // The panel's fill rides inside the frame's shadow Vec shape.
        let faded = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Rect(r) => r.fill.a() == 128 && r.rect.contains(diag_center),
                egui::Shape::Vec(parts) => parts.iter().any(|part| match part {
                    egui::Shape::Rect(r) => r.fill.a() == 128 && r.rect.contains(diag_center),
                    _ => false,
                }),
                _ => false,
            })
        };
        output = frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![egui::Event::PointerMoved(egui::pos2(10.0, 10.0))],
        );
        assert!(!faded(&output), "opaque while the pointer is elsewhere");
        output = frame_settings(&ctx, &mut editors, &mut settings, vec![egui::Event::PointerMoved(diag_center)]);
        assert!(faded(&output), "half clear while the pointer is over the strip");
        // The close button is the small one: its glyph fits in 18 points.
        let close = crate::ui::icons::global("x").expect("close glyph").id();
        let glyph = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh)
                    if mesh.texture_id == close
                        && (diag_center.y - mesh.calc_bounds().center().y).abs() < 40.0
                        && mesh.calc_bounds().center().y < diag_center.y =>
                {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .expect("close glyph painted");
        assert!(
            glyph.width() <= 18.0 && glyph.height() <= 18.0,
            "the close glyph stays small: {glyph:?}"
        );
        output = frame_settings(
            &ctx,
            &mut editors,
            &mut settings,
            vec![egui::Event::PointerMoved(egui::pos2(10.0, 10.0))],
        );
        assert!(!faded(&output), "opaque again once the pointer leaves");
    }

    #[test]
    fn the_sixth_diagnostic_is_reachable_in_a_short_editor() {
        let ctx = egui::Context::default();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = Editors::default();
        let target = target(46);
        let request = editors.open(target, "Short".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default {}\n".into()));
        editors.documents[0].source = "one()\ntwo()\nthree()\nfour()\nfive()\nsix()\n".into();
        let Action::Save { request, .. } = editors.documents[0].save().expect("save") else {
            panic!("save action")
        };
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(47),
                compiled: false,
                checked: true,
                errors: vec![
                    "(1, 1) first error".into(),
                    "(1, 2) second error".into(),
                    "(2, 1) third error".into(),
                    "(2, 2) fourth error".into(),
                    "(3, 1) fifth error".into(),
                    "(3, 2) sixth error".into(),
                ],
            }),
        );
        super::super::widgets::place_floater(&ctx, WINDOW_ID, egui::pos2(100.0, 100.0), Vec2::new(660.0, 300.0));
        // The console (open by default) would take most of a 300pt
        // window's height from the source — the short editor under
        // test is the window height, with the console folded away.
        editors.console_panel.open = false;
        let mut settings = settings::ScriptSettings::default();
        let mut output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        for _ in 0..3 {
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let laid_out = editors.documents[0].tools.source_rect.expect("source frame");
        let centre_of = |output: &egui::FullOutput, word: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == word => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
        };
        let first = centre_of(&output, "first error").expect("first diagnostic painted");
        assert!(
            first.y < laid_out.bottom(),
            "the first diagnostic stays over the source, not the footer"
        );
        // Collapsed: only the first shows, until the whole list is opened.
        assert_eq!(centre_of(&output, "sixth error"), None);
        let show_all = aurora_i18n::tr!("script-top-all-errors", count = 6i64).to_string();
        let opener = centre_of(&output, &show_all).expect("show-all action painted");
        for events in [
            vec![
                egui::Event::PointerMoved(opener),
                egui::Event::PointerButton {
                    pos: opener,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: opener,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events).textures_delta.clear();
        }
        output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        let first = centre_of(&output, "first error").expect("first diagnostic painted after opening");
        // Scroll the list inside the strip until the sixth row is in view.
        for _ in 0..3 {
            frame_settings(
                &ctx,
                &mut editors,
                &mut settings,
                vec![
                    egui::Event::PointerMoved(first),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: Vec2::new(0.0, -240.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    },
                ],
            )
            .textures_delta
            .clear();
            output = frame_settings(&ctx, &mut editors, &mut settings, vec![]);
        }
        let sixth = centre_of(&output, "sixth error").expect("sixth diagnostic painted");
        assert!(
            sixth.y < laid_out.bottom(),
            "the sixth diagnostic is reachable inside the source frame"
        );
        editing::select(&ctx, source_id(target), 0..0, true);
        for events in [
            vec![
                egui::Event::PointerMoved(sixth),
                egui::Event::PointerButton {
                    pos: sixth,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: sixth,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            frame_settings(&ctx, &mut editors, &mut settings, events).textures_delta.clear();
        }
        // Line 3 (index 2) at column 2: after "one()\n" and "two()\n".
        assert_eq!(editing::cursor(&ctx, source_id(target)).primary.index.0, 14);
    }

    #[test]
    fn the_waiting_word_retry_asks_for_the_running_state_again() {
        let ctx = egui::Context::default();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = Editors::default();
        let target = ScriptTarget {
            object: Uuid::from_u128(44),
            item: Uuid::from_u128(45),
        };
        let request = editors.open(target, "Waiting".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default {}\n".into()));
        let mut settings = settings::ScriptSettings::default();
        let theme = crate::theme::Theme::default();
        let mut run = |events: Vec<egui::Event>| {
            theme.apply(&ctx, 1.0);
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    super::super::layout::frame(ui.ctx(), &theme.palette(), false);
                    actions = editors.show(
                        ui.ctx(),
                        &theme.palette(),
                        &mut settings,
                        &mut super::super::color_picker::Preferences::default(),
                    );
                },
            );
            output.textures_delta.clear();
            (output, actions)
        };
        let (mut output, _) = run(vec![]);
        for _ in 0..3 {
            (output, _) = run(vec![]);
        }
        assert_eq!(strip_word_count(&output, aurora_i18n::tr!("script-waiting-running")), 1);
        let retry = aurora_i18n::tr!("script-retry").to_string();
        let button = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == retry => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
            .expect("the retry button is painted");
        let (_, pressed) = run(vec![
            egui::Event::PointerMoved(button),
            egui::Event::PointerButton {
                pos: button,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (_, released) = run(vec![egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(
            pressed
                .iter()
                .chain(released.iter())
                .any(|action| matches!(action, Action::QueryRunning(t) if *t == target)),
            "retry asks for the running state again"
        );

        // Putting the strip away must not strand the editor without a
        // retry: the status bar keeps one while the state is unknown.
        let texture = crate::ui::icons::global("x").expect("close glyph").id();
        let word_top = strip_word_top(&output, aurora_i18n::tr!("script-waiting-running")).expect("waiting word painted");
        let cross = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture && (mesh.calc_bounds().center().y - word_top).abs() < 25.0 => {
                    Some(mesh.calc_bounds().center())
                }
                _ => None,
            })
            .expect("the strip's cross is on the word's row");
        for events in [
            vec![
                egui::Event::PointerMoved(cross),
                egui::Event::PointerButton {
                    pos: cross,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: cross,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![],
        ] {
            (output, _) = run(events);
        }
        assert_eq!(
            strip_word_count(&output, aurora_i18n::tr!("script-waiting-running")),
            0,
            "the strip is put away"
        );
        let button = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == retry => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
            .expect("the status bar retry is still there");
        let (_, pressed) = run(vec![
            egui::Event::PointerMoved(button),
            egui::Event::PointerButton {
                pos: button,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (_, released) = run(vec![egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(
            pressed
                .iter()
                .chain(released.iter())
                .any(|action| matches!(action, Action::QueryRunning(t) if *t == target)),
            "the status bar retry asks again after the strip was put away"
        );

        // The reply it asks for is what lets the editor save again.
        use aurora_net::scripts::experiences::ScriptExperiences;
        let Action::Experiences { request, .. } = editors.load_experiences(target).expect("experiences") else {
            panic!("load experiences")
        };
        editors.experiences_loaded(
            request,
            target,
            ScriptExperiences {
                associated: Ok(Uuid::nil()),
                available: Ok(vec![]),
            },
        );
        editors.running(target, false, Some(CompileTarget::Mono));
        editors.documents[0].source = "changed".into();
        assert!(editors.documents[0].can_save(), "the reply re-enables save");
    }

    /// #7113: at an interface scale where the window's margins are not whole
    /// pixels, its width grew for as long as a side or a corner was held.
    #[test]
    fn every_edge_and_corner_follows_the_pointer_both_ways_at_any_interface_scale() {
        // (x: -1 left, 1 right; y: -1 top, 1 bottom; 0: that axis stays)
        const GRIPS: [(f32, f32); 8] = [
            (-1.0, 0.0),
            (1.0, 0.0),
            (0.0, -1.0),
            (0.0, 1.0),
            (-1.0, -1.0),
            (1.0, -1.0),
            (-1.0, 1.0),
            (1.0, 1.0),
        ];
        let short = "default\n{\n    state_entry()\n    {\n    }\n}\n".to_owned();
        let long = format!("// {}\n{short}", "a long comment ".repeat(20)).repeat(10);
        let theme = crate::theme::Theme::default();
        let screen = Vec2::new(1600.0, 1000.0);
        for scale in [1.0, 1.02, 1.09, 1.22, 1.25, 1.42, 1.5] {
            // (without and with the scroll bar)
            for source in [&short, &long] {
                for (x, y) in GRIPS {
                    let ctx = egui::Context::default();
                    ctx.set_zoom_factor(scale);
                    let mut settings = settings::ScriptSettings::default();
                    let mut editors = Editors::default();
                    // Per-script windows, as the grip measure below assumes.
                    settings.single_window = false;
                    let mut time = 0.0;
                    let mut frame = |editors: &mut Editors, events: Vec<egui::Event>| {
                        theme.apply(&ctx, 1.0);
                        time += 1.0 / 60.0;
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
                            time: Some(time),
                            events,
                            ..Default::default()
                        };
                        crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                            super::super::layout::frame(ui.ctx(), &theme.palette(), false);
                            editors.show(ui.ctx(), &theme.palette(), &mut settings, &mut Default::default());
                        }));
                    };
                    let t = target(1);
                    let load = editors.open(t, "Script".into(), true, true, 0).unwrap();
                    editors.loaded(load, t, Ok(source.clone()));
                    // (room on every side)
                    super::super::widgets::place_floater(&ctx, &window(t), egui::pos2(400.0, 200.0), Vec2::new(760.0, 560.0));
                    for _ in 0..10 {
                        frame(&mut editors, vec![]);
                    }
                    let shown = || ctx.memory(|m| m.area_rect(egui::Id::unique(window(t)))).unwrap();
                    let start = shown();
                    let grip = start.center() + Vec2::new(x, y) * start.size() * 0.5;
                    frame(&mut editors, vec![egui::Event::PointerMoved(grip)]);
                    frame(
                        &mut editors,
                        vec![egui::Event::PointerButton {
                            pos: grip,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    );
                    // outwards, held still, inwards past the start, held still
                    for by in [15.0, 40.0, 40.0, 40.0, 40.0, 40.0, 10.0, -20.0, -50.0, -50.0, -50.0, -50.0, -50.0] {
                        let out = Vec2::new(x, y) * by;
                        frame(&mut editors, vec![egui::Event::PointerMoved(grip + out)]);
                        let mut wanted = start;
                        *if x < 0.0 { &mut wanted.min.x } else { &mut wanted.max.x } += out.x;
                        *if y < 0.0 { &mut wanted.min.y } else { &mut wanted.max.y } += out.y;
                        let is = shown();
                        let off = (is.min - wanted.min).abs().max((is.max - wanted.max).abs()).max_elem();
                        assert!(
                            off <= 1.0,
                            "scale {scale}, grip ({x}, {y}) moved {by}: {is:?} instead of {wanted:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_retained_recovery_draft_uses_the_new_session_permissions_and_run_state() {
        let target = ScriptTarget {
            object: Uuid::from_u128(96),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        let load = editors.open(target, "Test".into(), true, true, 0).expect("load");
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.documents[0].experience.selected = Some(Uuid::nil());
        editors.documents[0].source = "syntax error".into();
        let Some(Action::Save { request, .. }) = editors.documents[0].save() else {
            panic!("save invalid source")
        };
        editors.saved(
            request,
            target,
            &Ok(ScriptSaved {
                asset: Uuid::from_u128(97),
                compiled: false,
                checked: true,
                errors: vec!["syntax error".into()],
            }),
        );
        editors.running(target, false, None);
        assert!(editors.documents[0].resume_running);
        editors.documents[0].source.push_str(" // offline draft");

        editors.disconnected();
        assert!(!editors.documents[0].resume_running);
        assert!(!editors.documents[0].recovery_choice_explicit);
        assert!(!editors.documents[0].can_edit);

        assert!(editors.open(target, "Test after reconnect".into(), true, true, 0).is_none());
        assert!(editors.documents[0].can_edit);
        editors.running(target, false, Some(CompileTarget::Mono));
        assert!(!editors.documents[0].resume_running);

        editors.documents[0].source = "default { state_entry() {} }".into();
        let Some(Action::Save { options, .. }) = editors.documents[0].save() else {
            panic!("save retained draft in the new session")
        };
        assert!(!options.running, "the new session's status replaces prior recovery intent");
    }
}
