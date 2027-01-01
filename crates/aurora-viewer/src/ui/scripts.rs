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
use std::time::Instant;
use uuid::Uuid;

pub mod backup;
mod colors;
mod debug;
mod dialogs;
pub(crate) mod editing;
mod experiences;
mod files;
pub(crate) use files::live_folder;
mod focus;
mod folding;
mod graphemes;
mod indent;
pub(crate) mod preprocessor;
pub mod recovery;
mod reference;
pub mod settings;
mod syntax;
mod view;
pub use focus::editor_focused;
pub(crate) use graphemes::align as align_to_character;
pub(crate) use indent::{edit_scoped as edit_code, read_only as show_code};
pub(crate) use syntax::highlight as highlight_lsl;

pub enum Action {
    Debug,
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
}

pub struct Editor {
    pub target: ScriptTarget,
    /// Inventory list that opened this editor, if any.
    pub(crate) inventory_owner: Option<egui::Id>,
    pub name: String,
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
    pub compile: CompileTarget,
    baseline_compile: CompileTarget,
    experience: experiences::State,
    lua_scripts: bool,
    running: Option<bool>,
    requested_running: Option<bool>,
    running_confirmation_retry: bool,
    run_intent_revision: u64,
    /// When the user last chose Run or Stop here.
    run_intent_at: Option<Instant>,
    // Keep the requested state when the simulator stops a failed compile.
    resume_running: bool,
    recovery_choice_explicit: bool,
    compile_failure_stop_pending: bool,
    recovery_in_flight: Option<bool>,
    running_correction: Option<bool>,
    status: String,
    errors: Vec<String>,
    compile_failed: bool,
    close_prompt: bool,
    close_after_save: bool,
    closed: bool,
    raise: bool,
    tools: view::Tools,
    recompile_allowed: bool,
    /// Compile errors of a recompile (`build::recompile`) to show once the
    /// source is there, so that a click on one goes to its line.
    reported: Option<(Vec<String>, Option<String>)>,
    processor_settings: settings::ScriptSettings,
    processor_environment: preprocessor::Environment,
    processing: Option<preprocessor::Job>,
}

impl Editor {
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
        self.run_intent_at = Some(Instant::now());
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
        self.run_intent_at = Some(Instant::now());
        self.requested_running = None;
        self.running_confirmation_retry = false;
        self.resume_running = running;
        self.recovery_choice_explicit = true;
        self.compile_failure_stop_pending = false;
    }

    /// What the script's running state is to be, when that is not (yet)
    /// what the simulator says: the state to take up again after a failed
    /// compile, or a Run, a Stop or a recovery not confirmed yet.
    fn running_intent(&self) -> Option<bool> {
        if self.compile_failed {
            Some(self.resume_running)
        } else {
            self.requested_running.or(self.recovery_in_flight)
        }
    }

    fn submit(&mut self) -> Option<Action> {
        let request = Uuid::new_v4();
        let running = self.running_intent().or(self.running).unwrap_or(false);
        self.saving = Some(PendingSave {
            request,
            source: self.source.clone(),
            compile: self.compile,
            experience: self.experience.selected,
            running,
            recovery: self.compile_failed || self.recovery_in_flight.is_some(),
            run_intent_revision: self.run_intent_revision,
        });
        self.status = aurora_i18n::tr!("script-saving").into();
        self.errors.clear();
        self.tools.error_in_source.clear();
        self.tools.diagnostics_processed = false;
        // the LSL preprocessor would mangle SLua source
        if self.processor_settings.preprocessor && self.compile != CompileTarget::Luau {
            self.status = aurora_i18n::tr!("script-preproc-processing").into();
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

#[derive(Default)]
pub struct Editors {
    pub documents: Vec<Editor>,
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

struct PendingInclude {
    owner: ScriptTarget,
    asset: Uuid,
    reply: std::sync::mpsc::Sender<Result<preprocessor::Include, String>>,
}

/// A recompile's errors in the editor: the status and list of a failed
/// save, counted in the text that recompile uploaded: a processed text
/// (by that recompile, where an include may have changed since the
/// editor's last save, or by an earlier save) when it differs from the
/// source it decodes to, else the source. Only while the editor still
/// holds the revision the recompile uploaded: once the script was saved
/// again, by the editor or elsewhere, the errors are of an older text and
/// the editor keeps its own state.
fn show_reported(e: &mut Editor, (errors, uploaded): (Vec<String>, Option<String>)) {
    if let Some(text) = &uploaded
        && preprocessor::decode(text) != e.baseline
    {
        log::info!("script editor: a recompile's errors are of an older revision of the script: not shown");
        return;
    }
    let processed = uploaded.filter(|text| preprocessor::decode(text) != *text);
    e.errors = errors;
    // the compiler's own lines: none was mapped to the source by an
    // earlier save
    e.tools.error_in_source.clear();
    e.compile_failed = true;
    e.status = aurora_i18n::tr!("script-compile-failed").into();
    e.tools.diagnostics_processed = processed.is_some();
    // as a preprocessed save leaves it: the processed text can be shown
    if let Some(text) = processed {
        e.tools.has_processed = true;
        e.tools.processed_source = text;
    }
}

impl Editors {
    pub fn show_debug(&mut self, ctx: &egui::Context, p: &Palette, messages: &mut crate::world::script_debug::Messages) {
        self.debug.show(ctx, p, messages);
    }
    pub fn open_debug(&mut self) {
        self.debug.open = true;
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

    pub fn request_running(&mut self, target: ScriptTarget, running: bool) {
        if let Some(editor) = self.documents.iter_mut().find(|editor| editor.target == target) {
            editor.request_running(running);
        }
    }

    /// The running state the editor of `target` is to give it, when the
    /// simulator has not confirmed it ([`Editor::running_intent`]), and when
    /// the user last chose one in it.
    pub fn running_intent(&self, target: ScriptTarget) -> Option<(bool, Option<Instant>)> {
        let editor = self.documents.iter().find(|e| e.target == target)?;
        editor.running_intent().map(|on| (on, editor.run_intent_at))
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
        self.backups.release();
        self.includes.clear();
        self.documents.retain(|e| e.dirty() || e.saving.is_some());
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
            e.status = aurora_i18n::tr!("script-disconnected").into();
        }
    }

    pub fn prepare_exit(&mut self) -> bool {
        let mut ready = true;
        for e in &mut self.documents {
            e.colors.cancel(&mut e.source);
            if e.dirty() || e.saving.is_some() {
                e.close_prompt = true;
                ready = false;
            }
        }
        ready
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
        let Some(e) = self.documents.first() else { return Vec::new() };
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
        if let Some(e) = self.documents.first_mut() {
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

    pub fn demo_insertion_events(&self, ctx: &egui::Context, frame: u64, mode: &str) -> Vec<egui::Event> {
        let Some(e) = self.documents.first() else { return Vec::new() };
        if matches!(frame, 323 | 324) {
            let Some(rect) = e.tools.insert_button else { return Vec::new() };
            let pos = rect.center();
            return vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 323,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
        }
        if (frame == 400 && mode == "insert-filter") || (frame == 326 && mode == "insert-empty") {
            return vec![egui::Event::Text(
                if mode == "insert-empty" { "no_matching_function" } else { "color" }.into(),
            )];
        }
        if frame == 350 && mode == "insert-filter" {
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
        let Some(e) = self.documents.first() else { return Vec::new() };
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
                    super::widgets::place_floater(ctx, &id, pos, size);
                }
                self.panels.search.begin(ctx, text_id, text_id, &e.source);
                self.panels.search.query = "llSay".into();
                self.panels.search.replacement = "llOwnerSay".into();
                self.panels.search.find(ctx, text_id, &e.source);
            }
            "preferences" | "word-wrap-preferences" => self.panels.preferences.open = true,
            "help" => {
                e.tools.help.open = true;
                e.tools.help.visit("llSay");
            }
            "preprocessor" | "processed" | "object-preprocessor" | "preprocessor-error" => {
                settings.preprocessor = true;
                e.processor_settings.clone_from(settings);
                e.source = if mode == "preprocessor-error" {
                    "#if 1\n#error Demo preprocessing error\n#endif\n".into()
                } else {
                    "#define CHANNEL 0\n#include \"library.lsl\"\nlist values = [1, 2];\ndefault\n{\n    state_entry()\n    {\n        values[1] = 42;\n        switch ((integer)values[1])\n        {\n            case 42: greet(CHANNEL); break;\n            default: llOwnerSay(\"Unexpected value\");\n        }\n    }\n}\n".into()
                };
                e.save();
            }
            _ => {}
        }
    }

    pub fn demo_processed(&mut self, ctx: &egui::Context) {
        if let Some(e) = self.documents.first_mut() {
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
        self.documents.remove(index);
        true
    }

    /// Opens the editor of a script item, or raises it. `flags` are the
    /// item's: its language sets the target of a new editor only, so a
    /// reopened one keeps what was chosen and saved (`CompileTarget::for_item`).
    pub fn open(&mut self, target: ScriptTarget, name: String, can_read: bool, can_edit: bool, flags: u32) -> Option<Uuid> {
        for editor in &mut self.documents {
            editor.tools.focus_start = false;
        }
        if let Some(editor) = self.documents.iter_mut().find(|e| e.target == target) {
            editor.raise = true;
            editor.tools.focus_start = true;
            editor.name = name;
            editor.can_read = can_read;
            editor.can_edit = can_edit;
            editor.can_reset = !target.object.is_nil();
            return None;
        }
        let request = can_read.then(Uuid::new_v4);
        self.documents.push(Editor {
            target,
            inventory_owner: None,
            name,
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
            can_reset: !target.object.is_nil(),
            compile: CompileTarget::for_item(flags),
            baseline_compile: CompileTarget::for_item(flags),
            experience: experiences::State::default(),
            lua_scripts: false,
            running: None,
            requested_running: None,
            running_confirmation_retry: false,
            run_intent_revision: 0,
            run_intent_at: None,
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
            errors: Vec::new(),
            compile_failed: false,
            close_prompt: false,
            close_after_save: false,
            closed: false,
            raise: true,
            tools: view::Tools::opening(),
            recompile_allowed: false,
            reported: None,
            processor_settings: settings::ScriptSettings::default(),
            processor_environment: preprocessor::Environment::default(),
            processing: None,
        });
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
                e.tools.processed_source.clone_from(&source);
                let source = preprocessor::decode(&source);
                e.tools.has_processed = source != e.tools.processed_source;
                e.tools.diagnostics_processed = false;
                e.baseline.clone_from(&source);
                e.source = source;
                e.loaded = true;
                e.compile_failed = false;
                e.errors.clear();
                e.status.clear();
                if let Some(errors) = e.reported.take() {
                    show_reported(e, errors);
                }
            }
            Err(reason) => e.status = reason,
        }
    }

    /// Whether an editor of `target` waits for its save's answer.
    pub fn saving(&self, target: ScriptTarget) -> bool {
        self.documents.iter().any(|e| e.target == target && e.saving.is_some())
    }

    /// A recompile saved `target` for `compile`: its editor's next save
    /// keeps that target, unless the user picked another one in it. An
    /// editor saving meanwhile names its own when its answer comes.
    pub fn recompiled(&mut self, target: ScriptTarget, compile: CompileTarget) {
        if let Some(e) = self.documents.iter_mut().find(|e| e.target == target && e.saving.is_none()) {
            if e.compile == e.baseline_compile {
                e.compile = compile;
            }
            e.baseline_compile = compile;
        }
    }

    /// Whether an editor of `target` is open.
    pub fn holds(&self, target: ScriptTarget) -> bool {
        self.documents.iter().any(|e| e.target == target)
    }

    /// The errors a recompile got for `target` with the text it uploaded,
    /// shown in its editor as a save's are (now, or once its source has
    /// loaded), if the editor still holds that revision. Not while the
    /// editor saves: its own answer is newer, and the save keeps the way
    /// its errors are read (processed text or source) until it comes.
    pub fn report_errors(&mut self, target: ScriptTarget, errors: Vec<String>, uploaded: Option<String>) {
        let Some(e) = self.documents.iter_mut().find(|e| e.target == target) else {
            return;
        };
        if e.saving.is_some() {
            return;
        }
        if e.loaded && e.loading.is_none() {
            show_reported(e, (errors, uploaded));
        } else {
            e.reported = Some((errors, uploaded));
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

    pub fn saved(&mut self, request: Uuid, target: ScriptTarget, result: &Result<ScriptSaved, String>) -> bool {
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
                e.baseline = pending.source;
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
                e.status = if !saved.compiled {
                    aurora_i18n::tr!("script-compile-failed")
                } else if saved.checked {
                    aurora_i18n::tr!("script-saved")
                } else {
                    aurora_i18n::tr!("script-saved-not-compiled")
                }
                .into();
                if e.close_after_save && saved.compiled && !e.dirty() {
                    e.closed = true;
                }
            }
            Err(reason) => e.status.clone_from(reason),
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
        for e in &mut self.documents {
            if e.closed {
                continue;
            }
            let id = format!("script_editor_{}_{}", e.target.object, e.target.item);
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
                        if let Some(pending) = pending
                            && !e.recovery_choice_explicit
                            && !e.compile_failure_stop_pending
                        {
                            e.resume_running = e.requested_running.or(e.running).unwrap_or(pending.running);
                        }
                        e.close_after_save = false;
                        e.compile_failed = true;
                        e.errors = vec![reason];
                        e.status = aurora_i18n::tr!("script-preproc-failed").into();
                    }
                }
            }
            if std::mem::take(&mut e.raise) {
                super::widgets::expand_floater(ctx, &id);
            }
            let mut open = true;
            let title = format!("{}{}", e.name, if e.dirty() { " *" } else { "" });
            focus::claim(
                ctx,
                egui::LayerId::new(egui::Order::Middle, egui::Id::unique(&id)),
                egui::Id::unique((&id, "source_text")),
            );
            Floater::new(
                &id,
                title,
                ctx.content_rect().center() - Vec2::new(330.0, 260.0),
                Vec2::new(660.0, 520.0),
            )
            .cascade(super::widgets::CascadeGroup::Script)
            .allow_partial_outside()
            .rename_title(e.name.clone(), e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none())
            .show(ctx, p, &mut open, |ui| {
                view::body(
                    ui,
                    p,
                    e,
                    egui::Id::unique((&id, "source_text")),
                    settings,
                    &mut self.panels,
                    &mut actions,
                );
            });
            if let Some(name) = super::widgets::take_title_rename(ctx, &id)
                && e.can_edit
                && e.loaded
                && e.saving.is_none()
                && e.loading.is_none()
                && name != e.name
            {
                actions.push(Action::Rename { target: e.target, name });
            }
            view::dialogs(
                ctx,
                p,
                e,
                egui::Id::unique((&id, "source_text")),
                settings,
                &mut self.panels,
                &mut actions,
            );
            let source_id = egui::Id::unique((&id, "source_text"));
            if let Some(literal) = e.colors.clicked.take() {
                e.colors.open(&mut e.source, ctx, source_id, egui::Id::unique(&id), literal);
            }
            e.colors.show(
                ctx,
                p,
                color_prefs,
                &mut e.source,
                e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none() && !e.tools.processed,
            );
            if !open {
                e.colors.cancel(&mut e.source);
                if e.dirty() || e.saving.is_some() {
                    e.close_prompt = true;
                } else {
                    e.closed = true;
                }
            }
            if e.close_prompt {
                let mut prompt_open = true;
                Floater::new(
                    &format!("{id}_close"),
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
                        }
                        if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                            e.close_prompt = false;
                            e.close_after_save = false;
                        }
                    });
                });
                if !prompt_open {
                    e.close_prompt = false;
                    e.close_after_save = false;
                }
            }
        }
        self.documents.retain(|e| {
            if e.closed
                && let Some(owner) = e.inventory_owner
            {
                crate::ui::inventory::return_focus_to(ctx, owner);
            }
            !e.closed
        });
        focus::find(ctx, &mut self.documents, &mut self.panels.search);
        // Draw the singleton after every editor has handled its commands. A
        // search opened in a later document must not also draw on the old one.
        let search = &mut self.panels.search;
        let mut bound = false;
        for e in &mut self.documents {
            let window = format!("script_editor_{}_{}", e.target.object, e.target.item);
            let id = egui::Id::unique((&window, "source_text"));
            if search.owns(id) {
                bound = true;
                let minimized = ctx
                    .data_mut(|d| d.get_persisted::<bool>(egui::Id::unique((&window, "minimized"))))
                    .unwrap_or(false);
                if !minimized && let Some(parent) = ctx.memory(|m| m.area_rect(egui::Id::unique(&window))) {
                    view::search(
                        ctx,
                        p,
                        e,
                        id,
                        search,
                        (egui::Id::unique(&window), parent),
                        settings.search_prefer_left,
                    );
                }
                break;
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
            super::super::widgets::place_floater(&ctx, &window(t), egui::pos2(100.0, 100.0), Vec2::new(900.0, 650.0));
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

            editing::select(&ctx, source_id(first), 3..7, false);
            ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((window(first), "minimized")), true));
            settle(&ctx, &mut editors);
            editors.open(first, "First".into(), true, true, 0);
            settle(&ctx, &mut editors);
            assert!(!super::super::widgets::floater_minimized(&ctx, &window(first)));
            assert!(ctx.memory(|m| m.has_focus(source_id(first))));
            assert_eq!(editing::cursor(&ctx, source_id(first)).as_sorted_char_range(), 0.into()..0.into());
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
            assert_eq!(
                editing::cursor(&ctx, source_id(second)).as_sorted_char_range(),
                20.into()..26.into()
            );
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
            super::super::widgets::place_floater(&ctx, &window(target), egui::pos2(100.0, 100.0), Vec2::new(1200.0, 650.0));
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
                ctx.read_response(query_id).unwrap().layer_id.id == egui::Id::unique(window(target)),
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
            super::super::widgets::place_floater(&ctx, &window(target), pos, size);
            settle(&ctx, &mut editors);
            let parent = ctx.memory(|m| m.area_rect(egui::Id::unique(window(target)))).unwrap();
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
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((window(target), "minimized")), true));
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
        let parent_id = egui::Id::unique(window(target));
        let search_id = egui::Id::unique(dialogs::Search::WINDOW);
        let query_id = search_id.with("query");
        super::super::widgets::place_floater(&ctx, &window(target), egui::pos2(470.0, 120.0), Vec2::new(660.0, 650.0));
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
        for (width, expected_inline) in [(1000.0, true), (1250.0, true), (660.0, false), (1000.0, true)] {
            super::super::widgets::place_floater(&ctx, &window(target), egui::pos2(100.0, 120.0), Vec2::new(width, 650.0));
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
                assert!((source_after.height() - source_before.height()).abs() < 1.5);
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
        super::super::widgets::place_floater(&ctx, &window(first), egui::pos2(260.0, 120.0), Vec2::new(1100.0, 650.0));
        editors.panels.search.begin(&ctx, source_id(first), source_id(first), "source");
        settle(&ctx, &mut editors);
        let owner = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(window(first)));
        let other = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(window(second)));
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
            let id = egui::Id::unique(window(target));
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
        for (target, x) in [(first, 50.0), (second, 780.0)] {
            let load = editors.open(target, "Activation".into(), true, true, 0).unwrap();
            editors.loaded(load, target, Ok("source".into()));
            super::super::widgets::place_floater(&ctx, &window(target), egui::pos2(x, 100.0), Vec2::new(660.0, 520.0));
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
            for _ in 0..2 {
                show(&ctx, &mut editors, vec![]);
            }
            let parent = ctx.memory(|m| m.area_rect(egui::Id::unique(window(target)))).unwrap();
            let editor = editors.documents.iter().find(|e| e.target == target).unwrap();
            let pos = match area {
                "title" => ctx
                    .read_response(egui::Id::unique(window(target)).with("title_double_click"))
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
                .read_response(egui::Id::unique(window(first)).with("title_double_click"))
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

    /// What a recompile saves the script with.
    #[test]
    fn a_stop_not_confirmed_yet_is_told_until_it_is() {
        let target = ScriptTarget {
            object: Uuid::from_u128(90),
            item: Uuid::from_u128(1),
        };
        let mut editors = Editors::default();
        assert_eq!(editors.running_intent(target), None, "not open");
        editors.open(target, "Test".into(), true, true, 0);
        editors.running(target, true, Some(CompileTarget::Mono));
        assert_eq!(editors.running_intent(target), None, "as the simulator says");
        editors.request_running(target, false);
        assert!(matches!(editors.running_intent(target), Some((false, Some(_)))));
        editors.running(target, false, None);
        assert_eq!(editors.running_intent(target), None);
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

    /// A recompile for another target while the editor is open: the next
    /// save keeps that target, but a target the user picked in the editor
    /// stays, and so does that of a save under way.
    #[test]
    fn a_recompile_gives_an_open_editor_its_target() {
        let target = target(84);
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        editors.running(target, true, Some(CompileTarget::Mono));
        editors.recompiled(target, CompileTarget::LslLuau);
        let e = &mut editors.documents[0];
        assert_eq!((e.compile, e.baseline_compile), (CompileTarget::LslLuau, CompileTarget::LslLuau));
        assert!(!e.dirty(), "nothing to save");
        e.compile = CompileTarget::Lsl2;
        editors.recompiled(target, CompileTarget::Mono);
        let e = &mut editors.documents[0];
        assert_eq!((e.compile, e.baseline_compile), (CompileTarget::Lsl2, CompileTarget::Mono));
        assert!(!editors.saving(target));
        assert!(editors.documents[0].save().is_some());
        assert!(editors.saving(target));
        editors.recompiled(target, CompileTarget::LslLuau);
        assert_eq!(editors.documents[0].baseline_compile, CompileTarget::Mono);
    }

    /// A recompile's errors shown in an open editor: the compiler's own
    /// lines, none read in the source by an earlier save; only for the
    /// revision it uploaded; and not while the editor saves, whose answer
    /// keeps its status and its way of reading.
    #[test]
    fn a_recompile_report_shows_raw_errors_of_its_revision_but_leaves_a_save_under_way() {
        let target = target(81);
        let mut editors = Editors::default();
        let load = editors.open(target, "Main".into(), true, true, 0).unwrap();
        editors.loaded(load, target, Ok("default {}".into()));
        editors.documents[0].tools.error_in_source = vec![true];
        // the recompile uploaded a processed text of this source: its errors
        // count in that text, not in what the editor's last save processed
        editors.documents[0].tools.processed_source = "older upload".into();
        let processed = "//start_unprocessed_text\n/*default {}*/\n//end_unprocessed_text\ndefault { }\n";
        editors.report_errors(target, vec!["(1, 1) : ERROR : Syntax error".into()], Some(processed.into()));
        let e = &editors.documents[0];
        assert!(e.compile_failed);
        assert!(e.tools.error_in_source.is_empty(), "the compiler's own lines");
        assert!(e.tools.diagnostics_processed);
        assert_eq!(e.tools.processed_source, processed);
        // uploaded as the source: they count in the source
        editors.report_errors(target, vec!["(1, 1) : ERROR : Syntax error".into()], Some("default {}".into()));
        assert!(!editors.documents[0].tools.diagnostics_processed);
        // the errors of an older revision leave the editor as it is
        let e = &mut editors.documents[0];
        e.compile_failed = false;
        e.errors.clear();
        e.status.clear();
        editors.report_errors(target, vec!["(3, 3) : ERROR : Old".into()], Some("default { old() {} }".into()));
        let e = &editors.documents[0];
        assert!(
            !e.compile_failed && e.errors.is_empty() && e.status.is_empty(),
            "an older revision's errors"
        );
        // while the editor saves: not shown
        editors.documents[0].source = "default { state_entry() {} }".into();
        assert!(editors.documents[0].save().is_some());
        let (status, processed) = {
            let e = &editors.documents[0];
            (e.status.clone(), e.tools.diagnostics_processed)
        };
        editors.report_errors(target, vec!["(2, 2) : ERROR : Other".into()], Some("default {}".into()));
        let e = &editors.documents[0];
        assert!(e.saving.is_some());
        assert_eq!(e.status, status);
        assert_eq!(e.tools.diagnostics_processed, processed);
        assert!(e.errors.is_empty(), "the save cleared them; the report is not shown");
    }

    /// A report waiting for the source is dropped when the source loaded
    /// is another revision than the one the recompile uploaded.
    #[test]
    fn a_waiting_recompile_report_is_dropped_for_another_revision() {
        let (older, current) = (target(82), target(83));
        let mut editors = Editors::default();
        for (t, uploaded) in [(older, "default { old() {} }"), (current, "default {}")] {
            let load = editors.open(t, "Main".into(), true, true, 0).unwrap();
            editors.report_errors(t, vec!["(1, 1) : ERROR : Syntax error".into()], Some(uploaded.into()));
            editors.loaded(load, t, Ok("default {}".into()));
        }
        let e = editors.documents.iter().find(|e| e.target == older).unwrap();
        assert!(!e.compile_failed && e.errors.is_empty(), "another revision's errors");
        let e = editors.documents.iter().find(|e| e.target == current).unwrap();
        assert!(e.compile_failed && e.errors.len() == 1, "the revision loaded");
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
    fn cascade_inventory_and_object_scripts_share_one_group_without_replacing_drafts() {
        let ctx = egui::Context::default();
        let mut editors = Editors::default();
        let mut settings = settings::ScriptSettings::default();
        let mut colors = super::super::color_picker::Preferences::default();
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
        let mut frame = 0;
        for target in targets {
            let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
            editors.loaded(request, target, Ok("default { state_entry() {} }".into()));
            for _ in 0..8 {
                frame += 1;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
                        time: Some(frame as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| {
                        editors.show(ui.ctx(), &crate::theme::Theme::default().palette(), &mut settings, &mut colors);
                    },
                );
                output.textures_delta.clear();
            }
        }
        let rects: Vec<_> = targets
            .iter()
            .map(|t| {
                ctx.memory(|m| {
                    m.area_rect(egui::Id::unique(format!("script_editor_{}_{}", t.object, t.item)))
                        .expect("script window")
                })
            })
            .collect();
        assert!(((rects[1].min - rects[0].min) - egui::Vec2::splat(32.0)).length() < 1.0);
        editors.documents[0].source.push_str("\n// Unsaved draft");
        assert!(editors.open(targets[0], "Script".into(), true, true, 0).is_none());
        assert_eq!(editors.documents.len(), 2);
        assert!(editors.documents[0].dirty());
        assert!(editors.documents[0].source.ends_with("// Unsaved draft"));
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
        assert!(editors.documents.iter().all(|e| e.close_prompt));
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
