// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloaterreg.cpp, llui/llfloaterreg.h, newview/llpreviewscript.cpp,
//   newview/llscripteditor.cpp, newview/llscripteditor.h,
//   llui/lltexteditor.cpp, llui/lltexteditor.h
//     Copyright (C) 2010-2012, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLScriptEdCore menus / button bar and LLScriptEditor gutter (Firestorm,
//! LGPL 2.1). Aurora keeps its flat widgets and always-visible experience list.

use super::{
    Action, Editor,
    dialogs::{Help, Panels, Search, Shortcuts},
    editing, files, indent, reference,
    settings::{ColorRole, ScriptSettings},
};
use crate::{
    theme::Palette,
    ui::{
        menu,
        widgets::{Floater, flat_button, overlay, overlay_opaque},
    },
};
use egui::{Id, RichText, Vec2};

/// Height of the editor's toolbar row: menus, icon buttons, the
/// experience picker and Save all stand this tall.
const TOOLBAR_BUTTON: f32 = 24.0;

/// Per-phase editor timings for `AURORA_EDITOR_TIMING=1` (see
/// docs/TESTING.md): summed over `source()` frames and logged (then
/// reset) every 60 frames, so a typing burst in a demo scenario
/// shows what each keystroke frame spends where.
#[derive(Default)]
pub(super) struct EditorTiming {
    layout: std::time::Duration,
    post: std::time::Duration,
    paint: std::time::Duration,
    /// Layout sub-phases: lexing, job building, and shaping.
    lex: std::time::Duration,
    job: std::time::Duration,
    fonts: std::time::Duration,
    /// Job-building sub-phases.
    custom: std::time::Duration,
    /// Breadcrumb cache freshness + refresh/build in `path_row`
    /// (outside `source()`'s own phases).
    crumb: std::time::Duration,
    pills: std::time::Duration,
    folding: std::time::Duration,
    tabstops: std::time::Duration,
    bracket: std::time::Duration,
    layout_calls: u32,
    frames: u32,
    edits: u32,
}

/// Whether the editor phase timings are collected.
fn editor_timing_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AURORA_EDITOR_TIMING").is_some())
}

/// One background index job: build the completion document and the
/// pill tags for one text version on the worker thread, so a
/// keystroke frame never pays those scans itself.
struct IndexJob {
    serial: u64,
    source: String,
    lua: bool,
    tokens: std::sync::Arc<Vec<super::syntax::Token>>,
}

struct IndexResult {
    serial: u64,
    source: String,
    lua: bool,
    document: super::completion::Document,
    tags: Vec<super::arg_pills::Tag>,
}

/// The index worker: one thread per editor, spawned on first use,
/// coalescing to the newest job while busy (stale builds are dropped
/// unseen). Exits when the editor's channels drop.
fn spawn_index_worker(jobs: std::sync::mpsc::Receiver<IndexJob>, results: std::sync::mpsc::Sender<IndexResult>) {
    std::thread::spawn(move || {
        while let Ok(mut job) = jobs.recv() {
            while let Ok(newer) = jobs.try_recv() {
                job = newer;
            }
            let lexed = super::syntax::lexed_tokens(&job.tokens, &job.source);
            let document = super::completion::Document::build_lexed(&job.source, job.lua, reference::all(job.lua), &lexed);
            let tags = super::arg_pills::scan_tags_tokens(&job.source, job.lua, &job.tokens);
            if results
                .send(IndexResult {
                    serial: job.serial,
                    source: job.source,
                    lua: job.lua,
                    document,
                    tags,
                })
                .is_err()
            {
                break;
            }
        }
    });
}

/// The background index worker's channels and pending state: jobs
/// out, results back, at most one pending generation. One field of
/// `Tools` so the layouter closure captures it disjointly from the
/// other editor fields.
#[derive(Default)]
struct IndexState {
    tx: Option<std::sync::mpsc::Sender<IndexJob>>,
    rx: Option<std::sync::mpsc::Receiver<IndexResult>>,
    pending: Option<(u64, String)>,
    next: u64,
    /// Pill tags from the worker, waiting for the layouter to measure
    /// and adopt them (measuring needs the UI thread's fonts).
    tags: Option<(String, Vec<super::arg_pills::Tag>)>,
}

impl IndexState {
    /// Queue a background build for `source` (unless that exact text
    /// is already pending), spawning the worker lazily.
    fn request(&mut self, source: &str, lua: bool, tokens: std::sync::Arc<Vec<super::syntax::Token>>) {
        if self.pending.as_ref().is_some_and(|(_, pending)| pending == source) {
            return;
        }
        if self.tx.is_none() {
            let (job_tx, job_rx) = std::sync::mpsc::channel();
            let (res_tx, res_rx) = std::sync::mpsc::channel();
            spawn_index_worker(job_rx, res_tx);
            self.tx = Some(job_tx);
            self.rx = Some(res_rx);
        }
        self.next += 1;
        let serial = self.next;
        self.pending = Some((serial, source.to_owned()));
        let job = IndexJob {
            serial,
            source: source.to_owned(),
            lua,
            tokens,
        };
        if let Some(tx) = &self.tx
            && tx.send(job).is_err()
        {
            self.tx = None;
            self.rx = None;
            self.pending = None;
        }
    }

    /// Adopt a finished background build, if any: its document into
    /// the cache fields, its tags stashed for the layouter. Results
    /// for superseded generations are dropped.
    fn poll(
        &mut self,
        doc_cache: &mut Option<DocCache>,
        doc_gen: &mut u64,
        hover_decl: &mut Option<(u64, std::ops::Range<usize>, Option<super::completion::Declaration>)>,
    ) {
        let Some(rx) = self.rx.take() else { return };
        while let Ok(result) = rx.try_recv() {
            self.adopt(result, doc_cache, doc_gen, hover_decl);
        }
        if self.rx.is_none() {
            self.rx = Some(rx);
        }
    }

    /// `poll`, waiting up to `timeout` for the pending build: the
    /// post-edit completion path gives the worker a bounded chance
    /// to land this frame (it has had the whole frame since the
    /// layouter queued it) instead of keeping the popup stale.
    fn poll_wait(
        &mut self,
        doc_cache: &mut Option<DocCache>,
        doc_gen: &mut u64,
        hover_decl: &mut Option<(u64, std::ops::Range<usize>, Option<super::completion::Declaration>)>,
        timeout: std::time::Duration,
    ) {
        let Some(rx) = self.rx.take() else { return };
        let deadline = std::time::Instant::now() + timeout;
        while self.pending.is_some() {
            let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            match rx.recv_timeout(remaining) {
                Ok(result) => self.adopt(result, doc_cache, doc_gen, hover_decl),
                Err(_) => break,
            }
        }
        if self.rx.is_none() {
            self.rx = Some(rx);
        }
        self.poll(doc_cache, doc_gen, hover_decl);
    }

    fn adopt(
        &mut self,
        result: IndexResult,
        doc_cache: &mut Option<DocCache>,
        doc_gen: &mut u64,
        hover_decl: &mut Option<(u64, std::ops::Range<usize>, Option<super::completion::Declaration>)>,
    ) {
        if !self.pending.as_ref().is_some_and(|(serial, _)| *serial == result.serial) {
            return;
        }
        self.pending = None;
        *doc_gen += 1;
        *hover_decl = None;
        self.tags = Some((result.source.clone(), result.tags));
        *doc_cache = Some((result.source, result.lua, crate::lsl_keywords::generation(), result.document));
    }
}

/// The layouter's document path: fresh when ready, else queued on
/// the worker and the previous text's document returned (callers
/// that need current-text tokens check freshness themselves); built
/// synchronously only when there is no document at all yet.
/// Field-wise, like `cached_document`, so the layouter closure
/// captures only these fields.
#[allow(clippy::too_many_arguments)]
fn document_bg_cached<'a>(
    cache: &'a mut Option<DocCache>,
    generation_count: &mut u64,
    hover_decl: &mut Option<(u64, std::ops::Range<usize>, Option<super::completion::Declaration>)>,
    lex_cache: &mut Option<(String, bool, std::sync::Arc<Vec<super::syntax::Token>>)>,
    index: &mut IndexState,
    source: &str,
    lua: bool,
) -> (&'a super::completion::Document, bool) {
    index.poll(cache, generation_count, hover_decl);
    if cache
        .as_ref()
        .is_some_and(|(text, language, known, _)| text == source && *language == lua && *known == crate::lsl_keywords::generation())
    {
        return (&cache.as_ref().expect("just checked").3, true);
    }
    let tokens = shared_tokens(lex_cache, source, lua);
    // Small texts build faster here than a thread round-trip takes;
    // the worker only pays off above roughly this size.
    if source.len() <= 64 * 1024 {
        let lexed = super::syntax::lexed_tokens(&tokens, source);
        return (cached_document(cache, generation_count, hover_decl, source, lua, &lexed), true);
    }
    index.request(source, lua, tokens.clone());
    if cache.is_some() {
        return (&cache.as_ref().expect("stale doc").3, false);
    }
    let lexed = super::syntax::lexed_tokens(&tokens, source);
    (cached_document(cache, generation_count, hover_decl, source, lua, &lexed), true)
}

#[derive(Default)]
pub(super) struct Tools {
    pub timing: EditorTiming,
    /// Tab stops by source (and tab width), rebuilt only on change:
    /// scanning the whole text on every layouter call cost a pass
    /// per frame even with no tabs in the file.
    tab_stops: Option<(String, usize, std::collections::HashMap<usize, usize>)>,
    /// The change-bars region by (baseline, shown) pair, for the
    /// same reason: diffing two whole texts per frame.
    changed_cache: Option<(String, String, Option<std::ops::Range<usize>>)>,
    /// The bracket pair the layouter found this frame, painted as an
    /// overlay by `paint_aids` (see there).
    bracket_now: Option<[std::ops::Range<usize>; 2]>,
    /// The shared tokenization of the current text: lexing it once
    /// per edit instead of once per subsystem (highlighter,
    /// completion index, pills, folding, minimap).
    lex_cache: Option<(String, bool, std::sync::Arc<Vec<super::syntax::Token>>)>,
    /// The caret-path analysis of the shown text (see
    /// `scripts::breadcrumb`), rebuilt only when the text, the
    /// processed flag or the language changes.
    breadcrumb_cache: Option<super::breadcrumb::Cache>,
    /// Rect of the caret-path row as last drawn (`None` when the
    /// window was too short for it): consulted by tests.
    pub(super) path_rect: Option<egui::Rect>,
    /// The background index worker state (see `spawn_index_worker`).
    index: IndexState,
    live_diagnostics: super::live_diagnostics::State,
    pub focus_start: bool,
    pub body_top: f32,
    pub search_slot: Option<egui::Ui>,
    header_width: f32,
    header_height: f32,
    pub help: Help,
    pub shortcuts: Shortcuts,
    pub insert_filter: String,
    insertion_open: bool,
    /// First result row of the Insert menu, where the demo pointer rests
    /// for the docs popover.
    pub insert_first_row: Option<egui::Rect>,
    /// Screen rect of the demo's hovered word, so the automated pointer
    /// rests mid-word whatever the layout: set while painting, read back
    /// as demo input on the next frame.
    pub demo_hover_rect: Option<egui::Rect>,
    /// Exact rect of the Save button, from its own response. The wrapper
    /// and scope responses span the whole row, so tests must use this one.
    pub control_save: Option<egui::Rect>,
    /// Separate highlighter for popover signatures, so hover popovers
    /// never disturb the editor's cached document.
    docs_highlight: super::syntax::Highlighter,
    /// Function the cursor waits on, with the start of the wait: popovers
    /// appear after a short hover, not at once.
    docs_hover: Option<(String, std::time::Instant)>,
    /// Row of the Insert menu the cursor waits on. The menu hangs over
    /// source text, so it needs its own timer: sharing the editor's
    /// would reset both waits.
    insert_hover: Option<(String, std::time::Instant)>,
    pub library: bool,
    pub goto: bool,
    pub goto_line: usize,
    pub processed: bool,
    pub processed_source: String,
    pub has_processed: bool,
    pub position: (usize, usize),
    pub scroll_to_cursor: bool,
    /// The minimap's rect as drawn this frame (`None` when it does
    /// not show).
    pub(super) overview_rect: Option<egui::Rect>,
    minimap_cache: Option<(String, bool, u64, usize, Vec<(Option<(usize, usize)>, ColorRole)>)>,
    /// The open completion list, its per-word dismissal, and the source
    /// and caret of the last frame: an edit is what opens the list.
    pub popup: Option<super::completion::Popup>,
    popup_dismissed: Option<(usize, String)>,
    popup_scroll: bool,
    prev_source: String,
    /// The container crumb was clicked: select the script's object
    /// in the world (consumed by the editors' frame loop).
    pub(super) container_pick: bool,
    /// The last laid-out galley and what it depends on (the layouter
    /// is called every frame; an unchanged text reuses it whole).
    galley_cache: Option<(GalleyKey, std::sync::Arc<egui::Galley>)>,
    prev_selection: std::ops::Range<usize>,
    prev_caret: usize,
    /// Whether the field had focus last frame: Escape clears it before
    /// the frame's UI runs, so the taken keys also accept this.
    prev_focus: bool,
    /// The active snippet fill, if any.
    pub snippet: Option<super::completion::SnippetSession>,
    /// The changed-line region computed this frame, for the minimap.
    changed_now: Option<std::ops::Range<usize>>,
    pill_cache: super::arg_pills::TagCache,
    /// Shaped pill faces by (name, font-and-scale key).
    pill_glyphs: std::collections::HashMap<(String, u64), std::sync::Arc<egui::Galley>>,
    /// Lexed/scanned snapshot of one source text, shared by brackets,
    /// candidates and hover; rebuilt only when its key changes.
    doc_cache: Option<(String, bool, u64, super::completion::Document)>,
    doc_gen: u64,
    hover_decl: Option<(u64, std::ops::Range<usize>, Option<super::completion::Declaration>)>,
    pub revert: bool,
    /// The source scroll offset last drawn, kept so the position comes
    /// back with the tab even though only one document renders at a time.
    pub(super) scroll_offset: Vec2,
    /// The same for the Preprocessed view, whose scroll area differs.
    pub(super) processed_scroll_offset: Vec2,
    /// Restore the kept offset at the next drawing of this document:
    /// set when its tab becomes the selected one again.
    pub(super) restore_scroll: bool,
    #[cfg(test)]
    pub(super) scroll_id: Option<Id>,
    pub file_job: Option<files::Job>,
    pub file_snapshot: String,
    pub external: Option<files::Watch>,
    /// The external editor is being launched: the script stays followed
    /// by the editor sync while its watch is replaced.
    pub external_starting: bool,
    pub external_snapshot: String,
    pub incoming: Option<String>,
    incoming_external: bool,
    pub diagnostics_processed: bool,
    /// Where each line of the last preprocessed upload came from.
    pub origins: Vec<Option<super::preprocessor::Origin>>,
    /// The errors (by index) moved to a line of the script itself: their
    /// click opens the source, not the preprocessed text.
    pub error_in_source: Vec<bool>,
    pub reset_history: bool,
    pub(super) footer_height: f32,
    /// What the strip over the source last showed when it was put away:
    /// it stays away until that key changes or a new word arrives.
    pub(super) strip_put_away: Option<String>,
    /// The strip key for which the full diagnostic list was opened.
    pub(super) strip_expanded_for: Option<String>,
    /// Where the source frame was laid out last frame, to anchor the strip.
    pub(super) source_rect: Option<egui::Rect>,
    can_undo: bool,
    can_redo: bool,
    history_cursor: Option<egui::text::CCursorRange>,
}

/// Everything a laid-out galley depends on: the text, the wrap it
/// was laid out at, the font and scale, the search and aid settings
/// baked into its sections, the caret's line (its background), the
/// collapsed folds, the palette, and the pill marks reserved in it.
/// A hit returns the cached galley without re-lexing,
/// re-building the job or re-shaping the whole text.
#[allow(clippy::struct_field_names)]
struct GalleyKey {
    text: String,
    wrap_bits: u32,
    font: egui::FontId,
    tab_width: usize,
    query: String,
    insensitive: bool,
    whole_words: bool,
    /// Packed settings: word_wrap, param_pills, current-line and
    /// bracket highlights, aids on, loaded, processed, lua, and
    /// whether the pill marks were fresh-cached for this text.
    flags: u64,
    caret_line: usize,
    collapsed_fp: u64,
    palette_fp: u64,
    scale_bits: u32,
    keywords_gen: u64,
    fonts_at: u64,
    pill_fp: u64,
}

type DocCache = (String, bool, u64, super::completion::Document);

/// The snapshot for `source` in the given cache fields, rebuilt only
/// when the text, language or catalogue generation changed. Field-wise
/// so callers inside the layouter capture only these fields.
fn cached_document<'a>(
    cache: &'a mut Option<DocCache>,
    generation_count: &mut u64,
    hover_decl: &mut Option<(u64, std::ops::Range<usize>, Option<super::completion::Declaration>)>,
    source: &str,
    lua: bool,
    lexed: &[super::syntax::Lexed],
) -> &'a super::completion::Document {
    let generation = crate::lsl_keywords::generation();
    let fresh = cache
        .as_ref()
        .is_some_and(|(text, language, known, _)| text == source && *language == lua && *known == generation);
    if !fresh {
        *cache = Some((
            source.to_owned(),
            lua,
            generation,
            super::completion::Document::build_lexed(source, lua, reference::all(lua), lexed),
        ));
        *generation_count += 1;
        *hover_decl = None;
    }
    &cache.as_ref().expect("just stored").3
}

/// The shared tokens of `source` in a lex cache, rebuilt only when
/// the text or language changed. Field-wise (like `cached_document`)
/// so the layouter closure captures only the cache field.
fn shared_tokens(
    cache: &mut Option<(String, bool, std::sync::Arc<Vec<super::syntax::Token>>)>,
    source: &str,
    lua: bool,
) -> std::sync::Arc<Vec<super::syntax::Token>> {
    if cache.as_ref().is_some_and(|(text, l, _)| text == source && *l == lua) {
        return cache.as_ref().expect("just checked").2.clone();
    }
    let tokens = std::sync::Arc::new(super::syntax::tokenize(source, lua));
    *cache = Some((source.to_owned(), lua, tokens.clone()));
    tokens
}

impl Tools {
    /// Whether the cached completion document belongs to `source`.
    fn document_is_fresh(&self, source: &str, lua: bool) -> bool {
        self.doc_cache
            .as_ref()
            .is_some_and(|(text, language, known, _)| text == source && *language == lua && *known == crate::lsl_keywords::generation())
    }

    /// The completion document for `source`, building it now when
    /// neither the cache nor the worker has it (hover, tests): the
    /// synchronous path.
    fn document(&mut self, source: &str, lua: bool) -> &super::completion::Document {
        self.index.poll(&mut self.doc_cache, &mut self.doc_gen, &mut self.hover_decl);
        if self.document_is_fresh(source, lua) {
            return &self.doc_cache.as_ref().expect("just checked").3;
        }
        let tokens = shared_tokens(&mut self.lex_cache, source, lua);
        let lexed = super::syntax::lexed_tokens(&tokens, source);
        cached_document(&mut self.doc_cache, &mut self.doc_gen, &mut self.hover_decl, source, lua, &lexed)
    }

    /// The completion document for the layouter: fresh when ready,
    /// else queued on the worker and the previous text's document
    /// returned (callers that need current-text tokens check
    /// `document_is_fresh`); built synchronously only when there is
    /// no document at all yet.
    fn document_bg(&mut self, source: &str, lua: bool) -> &super::completion::Document {
        document_bg_cached(
            &mut self.doc_cache,
            &mut self.doc_gen,
            &mut self.hover_decl,
            &mut self.lex_cache,
            &mut self.index,
            source,
            lua,
        )
        .0
    }

    pub fn opening() -> Self {
        Self {
            focus_start: true,
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, Default)]
enum Command {
    #[default]
    Save,
    Recompile,
    Reload,
    Revert,
    LocalHistory,
    Open,
    Export,
    Preferences,
    External,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Deselect,
    Find,
    Goto,
    Help,
    Keyword,
    Library,
    Debug,
    Indent,
    Outdent,
    LineComment,
    BlockComment,
    FoldAll,
    ExpandAll,
    GotoDefinition,
    Shortcuts,
}

fn visible_id(id: Id, processed: bool) -> Id {
    if processed { id.with("processed") } else { id }
}

fn text(e: &Editor) -> &str {
    if e.tools.processed { &e.tools.processed_source } else { &e.source }
}

/// Drop the popup and snippet state tied to text a whole-source
/// replacement (undo, revert, file open) supersedes.
pub(super) fn clear_transient(e: &mut Editor) {
    e.tools.snippet = None;
    e.tools.popup = None;
    e.tools.popup_dismissed = None;
}

/// The declaration holding at the caret, if the word there is one of the
/// script's own names.
fn definition_at(e: &Editor, ctx: &egui::Context, id: Id) -> Option<super::completion::Declaration> {
    let caret = editing::cursor(ctx, visible_id(id, e.tools.processed)).primary.index.0;
    super::completion::declaration_at(text(e), caret, e.lua(), reference::all(e.lua()))
}

/// The declaration at `at` in an owned copy of the source, through the
/// cached snapshot, memoised per word until the snapshot rebuilds.
fn declaration_cached(e: &mut Editor, source: &str, at: usize, lua: bool) -> Option<super::completion::Declaration> {
    let range = e.tools.document(source, lua).word_at(source, at, lua).map(|(range, _)| range)?;
    let generation = e.tools.doc_gen;
    if let Some((known_gen, known_range, cached)) = &e.tools.hover_decl
        && *known_gen == generation
        && *known_range == range
    {
        return cached.clone();
    }
    let decl = e.tools.document(source, lua).declaration_at(source, at, lua);
    e.tools.hover_decl = Some((generation, range, decl.clone()));
    decl
}

fn enabled(command: Command, e: &Editor, ctx: &egui::Context, id: Id) -> bool {
    let editable = e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none() && !e.tools.processed && !e.colors.active();
    let selection = !editing::cursor(ctx, visible_id(id, e.tools.processed)).is_empty();
    match command {
        Command::Save => e.can_save(),
        Command::Recompile => e.can_compile(),
        Command::Reload => e.can_read && !e.dirty() && e.saving.is_none() && e.loading.is_none(),
        Command::Revert => editable && e.dirty(),
        Command::LocalHistory => e.history_allowed && e.loaded,
        Command::Open | Command::External => editable && e.tools.file_job.is_none(),
        // a read-only editor saves no file (LLTextEditor::canLoadOrSaveToFile,
        // indra/llui/lltexteditor.cpp: !mReadOnly, set from is_modifiable in
        // LLPreviewLSL::loadAsset, indra/newview/llpreviewscript.cpp)
        Command::Export => e.loaded && e.can_edit && e.tools.file_job.is_none(),
        Command::Cut => editable && selection,
        Command::Copy => e.loaded && selection,
        Command::Paste => editable,
        Command::Undo => editable && e.tools.can_undo,
        Command::Redo => editable && e.tools.can_redo,
        Command::Indent | Command::Outdent | Command::LineComment | Command::BlockComment => editable,
        Command::FoldAll | Command::ExpandAll => e.loaded,
        Command::GotoDefinition => definition_at(e, ctx, id).is_some(),
        Command::SelectAll | Command::Deselect | Command::Find | Command::Goto | Command::Keyword | Command::Shortcuts => e.loaded,
        _ => true,
    }
}

fn run(
    command: Command,
    e: &mut Editor,
    ctx: &egui::Context,
    id: Id,
    settings: &ScriptSettings,
    prefs: &mut Panels,
    actions: &mut Vec<Action>,
) {
    if !enabled(command, e, ctx, id) {
        return;
    }
    let owner = id;
    let id = visible_id(id, e.tools.processed);
    match command {
        Command::Save => {
            if let Some(action) = e.save() {
                actions.push(action);
            }
        }
        Command::Recompile => actions.extend(e.recompile()),
        Command::Reload => {
            let request = uuid::Uuid::new_v4();
            e.loading = Some(request);
            e.loading_clear_epoch = None;
            e.loaded = false;
            e.say(aurora_i18n::tr!("common-loading-2"));
            actions.push(Action::Reload { request, target: e.target });
        }
        Command::Revert => e.tools.revert = true,
        Command::LocalHistory => actions.push(Action::LocalHistory(e.target)),
        Command::Open => {
            e.tools.file_snapshot.clone_from(&e.source);
            e.tools.file_job = Some(files::open(settings.convert_tabs));
        }
        Command::Export => e.tools.file_job = Some(files::save(e.name.clone(), e.source.clone(), e.lua())),
        // shown again, a minimized window expands (LLFloaterReg::showInstance)
        Command::Preferences => crate::ui::widgets::open_floater(ctx, super::dialogs::Preferences::WINDOW, &mut prefs.preferences.open),
        Command::External => {
            e.tools.file_snapshot.clone_from(&e.source);
            // the script takes the same file again: the watch of the last
            // launch ends now, not once the new one has written it
            e.tools.external = None;
            e.tools.external_starting = true;
            e.tools.file_job = Some(files::external(
                e.name.clone(),
                aurora_editor_sync::subscriptions::script_id(e.target.object, e.target.item),
                e.source.clone(),
                settings.external_editor.clone(),
                settings.convert_tabs,
                e.lua(),
            ));
        }
        Command::Undo | Command::Redo => {
            editing::undo(ctx, id, &mut e.source, matches!(command, Command::Redo));
            clear_transient(e);
            e.tools.scroll_to_cursor = true;
        }
        Command::Cut | Command::Copy => {
            let selected = editing::bytes(text(e), editing::cursor(ctx, id));
            ctx.copy_text(text(e)[selected].into());
            if matches!(command, Command::Cut) {
                let [a, b] = editing::cursor(ctx, id).sorted_cursors();
                editing::replace(ctx, id, &mut e.source, a.index.0..b.index.0, "");
            }
        }
        // LLTextEditor::paste (indra/llui/lltexteditor.cpp): the same paste
        // as Ctrl+V, played into the source by the shared text menu
        Command::Paste => actions.push(Action::Paste(id)),
        Command::SelectAll => editing::select(ctx, id, 0..text(e).chars().count(), true),
        Command::Deselect => {
            let at = editing::cursor(ctx, id).primary.index.0;
            editing::select(ctx, id, at..at, true);
        }
        Command::Find => prefs.search.begin(ctx, owner, id, text(e)),
        Command::Goto => e.tools.goto = true,
        Command::GotoDefinition => {
            if let Some(decl) = definition_at(e, ctx, owner) {
                editing::select(ctx, id, decl.range.start..decl.range.start, true);
                e.tools.scroll_to_cursor = true;
            }
        }
        Command::Help => ctx.open_url(egui::OpenUrl::new_tab(reference::url("", e.lua()))),
        Command::Keyword => {
            e.tools.help.open = true;
            e.tools.help.visit(editing::word(
                if e.tools.processed { &e.tools.processed_source } else { &e.source },
                editing::cursor(ctx, id).primary.index.0,
                e.lua(),
            ));
        }
        Command::Shortcuts => e.tools.shortcuts.open = true,
        Command::Library => e.tools.library = true,
        Command::Debug => actions.push(Action::Debug),
        Command::Indent | Command::Outdent | Command::LineComment | Command::BlockComment => {
            let command = match command {
                Command::Indent => editing::SelectionCommand::Indent,
                Command::Outdent => editing::SelectionCommand::Outdent,
                Command::LineComment => editing::SelectionCommand::LineComment,
                Command::BlockComment => editing::SelectionCommand::BlockComment,
                _ => unreachable!("selection command"),
            };
            if !editing::selection_command(ctx, id, &mut e.source, command) {
                e.fail(aurora_i18n::tr!("script-selection-edit-failed"));
            }
        }
        Command::FoldAll => {
            e.folding
                .sync(if e.tools.processed { &e.tools.processed_source } else { &e.source }, None);
            e.folding.collapse_all();
            editing::select(ctx, id, 0..0, false);
        }
        Command::ExpandAll => e.folding.expand_all(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn body(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    mut other: Option<&mut Editor>,
    other_id: Option<Id>,
    mut split: Option<&mut SplitState>,
    settings: &mut ScriptSettings,
    prefs: &mut Panels,
    actions: &mut Vec<Action>,
    tabs: &[TabInfo],
    selected: &Option<aurora_net::scripts::ScriptTarget>,
    tabs_state: &mut TabBarState,
    drag: &mut Option<TabDrag>,
    group: usize,
    console: &mut ConsolePanelState,
    console_lines: &std::collections::VecDeque<super::ConsoleEntry>,
) -> (Option<TabPick>, Option<ConsolePick>) {
    let ctx = ui.ctx().clone();
    e.tools.body_top = ui.cursor().top();
    e.tools.search_slot = None;
    let gap = ui.spacing().item_spacing.x;
    let search_width = Search::inline_width(ui);
    let inline = settings.search_inline
        && prefs.search.owns(id)
        && e.tools.header_width > 0.0
        && e.tools.header_height >= Search::inline_min_height(ui)
        && ui.available_width() >= e.tools.header_width + gap + search_width;

    if inline {
        let left = ui.available_width() - gap - search_width;
        ui.horizontal_top(|ui| {
            let header = ui.allocate_ui_with_layout(Vec2::new(left, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                header(ui, p, e, id, &mut *settings, prefs, actions);
            });
            e.tools.header_height = header.response.rect.height();
            let (rect, _) = ui.allocate_exact_size(Vec2::new(search_width, e.tools.header_height), egui::Sense::hover());
            if !ui.is_sizing_pass() && ui.is_enabled() {
                // Render the shared controls after all editor commands have
                // selected their owner, using this editor's layer and style.
                e.tools.search_slot = Some(
                    ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt("inline_search")
                            .max_rect(rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    ),
                );
            }
        });
    } else {
        let header = ui.scope(|ui| header(ui, p, e, id, &mut *settings, prefs, actions));
        e.tools.header_height = header.response.rect.height();
    }
    // The document tabs under the toolbar, over the source: the room
    // they take comes out of the source height measured below. No
    // tabs are passed with separate windows (single window mode off).
    // The selected tab takes the source panel's own fill, so the
    // panel's border shows on it and the two read as one surface.
    // Split wide, each pane carries its own bar in its column (the
    // left bar the window's state, the right bar the split's), and a
    // pick loads into that pane; split narrow, the one bar shown is
    // the active pane's, with its state.
    let panel_fill = settings.color(ColorRole::Background, p);
    let tab_pick = if tabs.is_empty() {
        None
    } else if split.is_some() && other.is_some() && ui.available_width() >= 2.0 * SPLIT_MIN_W + DIVIDER_W {
        let total_w = ui.available_width();
        let avail = total_w - DIVIDER_W;
        let split_state = split.as_mut().expect("checked above");
        let min_ratio = SPLIT_MIN_W / avail;
        split_state.ratio = split_state.ratio.clamp(min_ratio, 1.0 - min_ratio);
        let left_w = avail * split_state.ratio;
        let right_selected = Some(split_state.right);
        let mut pick = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                let active_tab = if split_state.right_active {
                    Some(split_state.right)
                } else {
                    *selected
                };
                if let Some(picked) = document_tabs(ui, p, tabs, selected, active_tab, tabs_state, drag, group, panel_fill, false) {
                    pick = Some(picked);
                }
            });
            ui.add_space(DIVIDER_W);
            ui.allocate_ui_with_layout(Vec2::new(avail - left_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                let active_tab = if split_state.right_active {
                    Some(split_state.right)
                } else {
                    *selected
                };
                if let Some(picked) = document_tabs(
                    ui,
                    p,
                    &split_state.tab_infos,
                    &right_selected,
                    active_tab,
                    &mut split_state.tabs_state,
                    drag,
                    group,
                    panel_fill,
                    true,
                ) {
                    pick = Some(picked);
                }
            });
        });
        pick
    } else {
        // Narrow (or unsplit): only one pane's bar is drawn, so the
        // other pane's stored bar rects are a previous layout's and
        // must not answer a drop (the undrawn pane's source rect is
        // cleared where the other source is drawn, below).
        match split.as_deref() {
            Some(s) if s.right_active => {
                tabs_state.bar_rect = None;
                tabs_state.rects.clear();
                tabs_state.close_rects.clear();
            }
            Some(_) => {
                if let Some(s) = split.as_deref_mut() {
                    s.tabs_state.bar_rect = None;
                    s.tabs_state.rects.clear();
                    s.tabs_state.close_rects.clear();
                }
            }
            None => {}
        }
        match split.as_mut() {
            Some(split_state) if split_state.right_active => {
                let active_selected = Some(e.target);
                document_tabs(
                    ui,
                    p,
                    &split_state.tab_infos,
                    &active_selected,
                    Some(e.target),
                    &mut split_state.tabs_state,
                    drag,
                    group,
                    panel_fill,
                    true,
                )
            }
            _ => {
                let active_selected = if split.is_some() { Some(e.target) } else { *selected };
                document_tabs(
                    ui,
                    p,
                    tabs,
                    &active_selected,
                    Some(e.target),
                    tabs_state,
                    drag,
                    group,
                    panel_fill,
                    false,
                )
            }
        }
    };
    // Measure the actual controls: the tabs and diagnostics.
    // Repaint after a width/status change, without replaying
    // asynchronous actions.
    let footer_height = if e.tools.footer_height > 0.0 {
        e.tools.footer_height
    } else {
        155.0
    };
    // The output console, when open, takes its height (and its
    // handle's) out of the source, like the footer does: the handle
    // hugs the text box above and the panel below, the status bar
    // pinned at the bottom.
    let row_reserved = if console.open { CONSOLE_HANDLE_H } else { 0.0 };
    // With the console open the panel nests flush into the status
    // bar (no layout spacing between them, see below), so its
    // height reserves no trailing spacing either.
    let spacing_y = ui.spacing().item_spacing.y;
    let tail_spacing = if console.open { 0.0 } else { spacing_y };
    // Keep the processed view cleared when the switch does not apply
    // (for example on SLua scripts, or when the preprocessor is off
    // with no processed text at hand).
    if !view_switch_applies(e, settings) {
        e.tools.processed = false;
    }
    // The source keeps at least 48pt under the open console: the
    // same floor in the console's maximum and in the source's own,
    // so the two reservations always add up to the space there is.
    // The panel's frame stroke (1pt a side) sits outside the height
    // the panel draws to, so it is reserved with the panel as well.
    // Down to 36pt in a tiny window: below the dragged minimum,
    // but the panel giving way beats the window growing to fit it.
    let max_console = (ui.available_height() - footer_height - row_reserved - tail_spacing - 2.0 - 48.0 - 2.0).max(36.0);
    // Apply last frame's splitter travel now, before the heights
    // below are reserved: the source then shrinks in the same frame
    // the panel grows, so the window's total never exceeds its
    // rect. Applied inside the panel instead, the panel grew
    // against a source sized for the old height for one frame, and
    // a resizable window that was not full-height kept that excess
    // (egui's Resize only ever grows), extending at the bottom on
    // every drag frame instead of trading source for console.
    if console.open {
        let delta = std::mem::take(&mut console.pending_height_delta);
        if delta != 0.0 {
            let hi = max_console.clamp(36.0, 480.0);
            let resized = (settings.console_height_px() - delta).clamp(36.0, hi).round() as u16;
            if settings.console_height != resized {
                settings.console_height = resized;
                actions.push(Action::SettingsChanged);
            }
        }
    } else {
        console.pending_height_delta = 0.0;
    }
    let console_reserved = if console.open {
        settings.console_height_px().min(max_console) + 2.0
    } else {
        0.0
    };
    let height = (ui.available_height() - footer_height - row_reserved - console_reserved - tail_spacing - 2.0).max(if console.open {
        48.0
    } else {
        120.0
    });
    // egui advances past a widget by the spacing in force when it
    // was laid out: with the console open that advance after the
    // source frame must be nil too, or every frame's content is a
    // spacing taller than the space the heights above reserved,
    // and the window grows a spacing a frame to fit it.
    if console.open {
        ui.spacing_mut().item_spacing.y = 0.0;
    }
    // The source, once per pane when this window is split: the tab
    // bar above and the console and status bar below render once, for
    // the active pane's document (`e`); the other pane is `other`.
    // Too narrow for both panes' minimum widths, only the active pane
    // renders, at full width, and the split record is kept.
    let right_active = split.as_ref().is_some_and(|s| s.right_active);
    let total_w = ui.available_width();
    let panes = if total_w >= 2.0 * SPLIT_MIN_W + DIVIDER_W {
        match (split.as_mut(), other.as_deref_mut()) {
            (Some(split_state), Some(other_e)) => Some((split_state, other_e)),
            _ => None,
        }
    } else {
        None
    };
    if let Some((split_state, other_e)) = panes {
        if !view_switch_applies(other_e, settings) {
            other_e.tools.processed = false;
        }
        let avail = total_w - DIVIDER_W;
        let min_ratio = SPLIT_MIN_W / avail;
        split_state.ratio = split_state.ratio.clamp(min_ratio, 1.0 - min_ratio);
        let left_w = avail * split_state.ratio;
        let panes_left = ui.cursor().min.x;
        let (left_e, right_e): (&mut Editor, &mut Editor) = if right_active { (other_e, &mut *e) } else { (&mut *e, other_e) };
        let (left_id, right_id) = if right_active {
            (other_id.expect("split pane id"), id)
        } else {
            (id, other_id.expect("split pane id"))
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(Vec2::new(left_w, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                source(ui, p, left_e, left_id, settings, height, &prefs.search, !tabs.is_empty());
            });
            let (divider_rect, resp) = ui.allocate_exact_size(Vec2::new(DIVIDER_W, height), egui::Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // No resting separator: the split reads from the two
            // source frames themselves, and the divider shows only
            // while it is being hovered or dragged.
            if resp.hovered() || resp.dragged() {
                let mid = divider_rect.center().x;
                ui.painter().line_segment(
                    [egui::pos2(mid, divider_rect.top()), egui::pos2(mid, divider_rect.bottom())],
                    egui::Stroke::new(1.0, p.violet_light),
                );
            }
            if resp.dragged()
                && let Some(pointer) = resp.interact_pointer_pos()
            {
                split_state.ratio = ((pointer.x - panes_left) / avail).clamp(min_ratio, 1.0 - min_ratio);
            }
            ui.allocate_ui_with_layout(Vec2::new(avail - left_w, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                source(ui, p, right_e, right_id, settings, height, &prefs.search, !tabs.is_empty());
            });
        });
        if !ui.is_sizing_pass()
            && let Some(other_e) = other.as_deref_mut()
            && other_e.loaded
            && other_e.can_read
        {
            let lua = other_e.lua();
            let shown = if other_e.tools.processed {
                &other_e.tools.processed_source
            } else {
                &other_e.source
            };
            other_e.tools.live_diagnostics.update(shown, lua, other_e.tools.processed, &ctx);
        }
    } else {
        if let Some(other_e) = other.as_deref_mut() {
            // Not rendered this frame: its old rect must not answer a drop.
            other_e.tools.source_rect = None;
        }
        source(ui, p, e, id, settings, height, &prefs.search, !tabs.is_empty());
    }
    if !ui.is_sizing_pass() && e.loaded && e.can_read {
        let lua = e.lua();
        let shown = if e.tools.processed { &e.tools.processed_source } else { &e.source };
        e.tools.live_diagnostics.update(shown, lua, e.tools.processed, &ctx);
    }
    // The source frame paints after the tabs. Erase only its top stroke
    // inside the visible selected tab, leaving both tab side strokes
    // intact: each pane's own selected tab, when split wide (the other
    // pane's source rect is None while it is not drawn, which skips it).
    let left_rect = if right_active {
        other.as_ref().and_then(|o| o.tools.source_rect)
    } else {
        e.tools.source_rect
    };
    let right_rect = if right_active {
        e.tools.source_rect
    } else {
        other.as_ref().and_then(|o| o.tools.source_rect)
    };
    if !tabs.is_empty() && drag.is_none() {
        let paint_seam = |view: egui::Rect, source: egui::Rect, tab: egui::Rect| {
            let left = (tab.left() + 1.0).max(view.left()).max(source.left() + 1.0);
            let right = (tab.right() - 1.0).min(view.right()).min(source.right() - 1.0);
            if right > left {
                let seam = egui::Rect::from_min_max(egui::pos2(left, source.top() - 1.0), egui::pos2(right, source.top() + 1.0));
                ui.painter().rect_filled(seam, 0.0, panel_fill);
            }
        };
        if let (Some(target), Some(view), Some(source)) = (selected, tabs_state.viewport, left_rect)
            && let Some(tab) = tabs_state.rects.get(target)
        {
            paint_seam(view, source, *tab);
        }
        if let (Some(split), Some(source)) = (split.as_ref(), right_rect)
            && let Some(view) = split.tabs_state.viewport
            && let Some(tab) = split.tabs_state.rects.get(&split.right)
        {
            paint_seam(view, source, *tab);
        }
    }
    ui.spacing_mut().item_spacing.y = spacing_y;
    // Over the source's top, below the toolbar: painting it last over the
    // source frame leaves its layout, scroll and caret where they were.
    top_strip(ui, p, e, id, actions);
    let mut console_pick = None;
    if console.open {
        console_pick = console_panel(ui, p, e, id, settings, console, console_lines, max_console);
    }
    if console.open {
        ui.spacing_mut().item_spacing.y = 0.0;
    }
    let footer = ui.scope(|ui| footer(ui, p, e, id, settings, actions, &mut console.open));
    ui.spacing_mut().item_spacing.y = spacing_y;
    if (e.tools.footer_height - footer.response.rect.height()).abs() > 0.5 {
        e.tools.footer_height = footer.response.rect.height();
        ctx.request_repaint();
    }
    (tab_pick, console_pick)
}

fn header(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    settings: &mut ScriptSettings,
    prefs: &mut Panels,
    actions: &mut Vec<Action>,
) {
    let ctx = ui.ctx().clone();
    let mut chosen = None;
    // The menu bar sizes itself to `interact_size`, leaving a gap above
    // its text: the script menus take the toolbar's 24pt row height.
    // The rest of this header sizes itself.
    ui.spacing_mut().interact_size.y = TOOLBAR_BUTTON;
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button(aurora_i18n::tr!("script-menu-file"), |ui| {
            super::focus::claim(&ctx, ui.layer_id(), id);
            for (command, icon, label) in [
                (Command::Save, "device-floppy-filled", aurora_i18n::tr!("common-save")),
                (Command::Recompile, "hammer", aurora_i18n::tr!("script-recompile")),
                (Command::Revert, "restore", aurora_i18n::tr!("script-menu-revert")),
                (Command::LocalHistory, "history", aurora_i18n::tr!("script-history-title")),
                (Command::Reload, "refresh", aurora_i18n::tr!("build-ui-contents-refresh")),
                (Command::Open, "folder-open-filled", aurora_i18n::tr!("script-menu-open")),
                (Command::Export, "download-filled", aurora_i18n::tr!("script-menu-export")),
                (Command::External, "external-link-filled", aurora_i18n::tr!("script-menu-external")),
                (Command::Preferences, "settings-filled", aurora_i18n::tr!("script-menu-preferences")),
            ] {
                if menu::item_if(ui, p, icon, label, enabled(command, e, &ctx, id)) {
                    chosen = Some(command);
                }
            }
        });
        ui.menu_button(aurora_i18n::tr!("script-menu-edit"), |ui| {
            edit_menu(ui, p, e, id, &mut chosen);
        });
        ui.menu_button(aurora_i18n::tr!("script-menu-format"), |ui| {
            format_menu(ui, p, e, id, &mut *settings, &mut chosen, actions);
        });
        insertion(ui, p, e, id, settings);
        ui.menu_button(aurora_i18n::tr!("script-menu-help"), |ui| {
            super::focus::claim(&ctx, ui.layer_id(), id);
            for (command, icon, label) in [
                (Command::Help, "help-circle-filled", aurora_i18n::tr!("script-menu-help")),
                (Command::Keyword, "book-filled", aurora_i18n::tr!("script-help-keyword")),
                (Command::Shortcuts, "keyboard-filled", aurora_i18n::tr!("script-shortcuts-title")),
                (Command::Library, "library-filled", aurora_i18n::tr!("script-help-library")),
                (Command::Debug, "bug-filled", aurora_i18n::tr!("script-debug-title")),
            ] {
                if menu::item_if(ui, p, icon, label, enabled(command, e, &ctx, id)) {
                    chosen = Some(command);
                }
            }
        });
    });
    ui.horizontal(|ui| {
        let left = ui.cursor().left();
        for (command, icon, label) in [
            (Command::Export, "download-filled", aurora_i18n::tr!("script-menu-export")),
            (Command::Open, "folder-open-filled", aurora_i18n::tr!("script-menu-open")),
            (Command::External, "external-link-filled", aurora_i18n::tr!("script-menu-external")),
            (Command::Cut, "cut", aurora_i18n::tr!("script-edit-cut")),
            (Command::Copy, "copy-filled", aurora_i18n::tr!("script-edit-copy")),
            (Command::Paste, "clipboard-text-filled", aurora_i18n::tr!("script-edit-paste")),
            (Command::Undo, "arrow-back-up", aurora_i18n::tr!("script-edit-undo")),
            (Command::Redo, "arrow-forward-up", aurora_i18n::tr!("script-edit-redo")),
            (Command::Find, "search-filled", aurora_i18n::tr!("script-search-title")),
            (Command::Preferences, "settings-filled", aurora_i18n::tr!("script-menu-preferences")),
        ] {
            if bare_icon_button(ui, p, icon, label, enabled(command, e, &ctx, id), false, TOOLBAR_BUTTON) {
                chosen = Some(command);
            }
        }
        let icons_right = ui.cursor().left();
        let controls_left = controls(ui, p, e, actions);
        // The whole row counts towards the inline Find check: the icon
        // group plus the far-end controls (picker, pause, reset, save).
        e.tools.header_width = (icons_right - left) + (ui.max_rect().right() - controls_left);
    });
    if let Some(command) = chosen {
        run(command, e, &ctx, id, settings, prefs, actions);
    }
    if ctx.memory(|m| m.has_focus(visible_id(id, e.tools.processed))) {
        for (key, command) in [
            (egui::Key::S, Command::Save),
            (egui::Key::G, Command::Goto),
            (egui::Key::O, Command::Open),
        ] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key)) {
                run(command, e, &ctx, id, settings, prefs, actions);
            }
        }
    }
}

/// The runtime picker of the status bar: a dropdown that reads as its word
/// on the bar, its caret on the name. The Lua targets need a region with
/// SLua, as LLScriptEdCore::postBuild enables them from LuaScriptsEnabled.
/// Its slot is reserved at the widest engine name, so switching engines
/// never shifts the controls to its left.
fn compile_target(ui: &mut egui::Ui, p: &Palette, e: &mut Editor) {
    let said = engine_label(e.compile);
    let width = ENGINES
        .iter()
        .map(|engine| word_width(ui, &engine_label(*engine)))
        .fold(0.0, f32::max);
    plain_dropdown(ui, p, "bar_runtime", width, &said, |ui| {
        for engine in ENGINES {
            let lua = matches!(
                engine,
                aurora_net::scripts::CompileTarget::LslLuau | aurora_net::scripts::CompileTarget::Luau
            );
            ui.add_enabled_ui(!lua || e.lua_scripts, |ui| {
                ui.selectable_value(&mut e.compile, engine, engine_label(engine));
            });
        }
    });
}

/// A bare icon button: no tile at rest, a raised face under the
/// pointer, and a pressed state (a status toggle on, a running
/// script's pause) as a raised face with the glyph in violet. The
/// header and status bar icons share it, so neither reads as a row
/// of dark squares.
fn bare_icon_button(ui: &mut egui::Ui, p: &Palette, icon: &str, tip: &str, enabled: bool, pressed: bool, side: f32) -> bool {
    let resp = bare_icon_button_resp(ui, p, icon, tip, enabled, pressed, side);
    enabled && resp.clicked()
}

/// Shared face and ink for controls in the editor's two bars.
fn bar_control_colors(p: &Palette, enabled: bool, active: bool, hovered: bool) -> (Option<egui::Color32>, egui::Color32) {
    if active {
        (Some(p.raised), p.violet_light)
    } else if !enabled {
        (None, p.muted_dim)
    } else if hovered {
        (Some(p.raised.gamma_multiply(0.45)), p.ink)
    } else {
        (None, p.muted)
    }
}

/// [`bare_icon_button`] as a response, for a widget anchored on the
/// button (the console's filter popup).
fn bare_icon_button_resp(ui: &mut egui::Ui, p: &Palette, icon: &str, tip: &str, enabled: bool, pressed: bool, side: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let hot = enabled && resp.hovered();
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let (fill, col) = bar_control_colors(p, enabled, pressed, hot);
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, radius, fill);
    }
    match crate::ui::icons::global(icon) {
        Some(texture) => {
            ui.painter().image(
                texture.id(),
                egui::Rect::from_center_size(rect.center(), Vec2::splat(side * 0.7)),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                col,
            );
        }
        None => {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                icon,
                egui::FontId::proportional(10.0),
                col,
            );
        }
    }
    resp.on_hover_text(tip)
}

/// Save as a compact flat button: the shared face at 12pt with the
/// picker's tight padding (6 points a side). It stays local because the
/// shared button keeps 12.5pt and a 24pt pad for the whole viewer. While
/// the save runs, a spinning arc takes the icon's place; the toolbar
/// shows nothing of its own.
fn save_button(ui: &mut egui::Ui, p: &Palette, label: &str, saving: bool) -> egui::Response {
    const ICON: f32 = 15.0;
    const GAP: f32 = 5.0;
    const SIDE: f32 = 6.0;
    let enabled = ui.is_enabled();
    let clickable = enabled && !saving;
    let fade = if clickable || saving { 1.0 } else { 0.45 };
    let font = crate::ui::widgets::control_font(ui, 12.0);
    // The primary action when it can save: solid violet, on-accent
    // text, like the shared primary buttons; muted flat otherwise.
    let ink = if clickable { p.on_accent } else { p.ink.gamma_multiply(fade) };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, ink);
    let width = SIDE + ICON + GAP + galley.size().x + SIDE;
    // the toolbar height, unless enlarged text needs more room (the
    // experience picker's measure)
    let height = (galley.size().y + 8.0).max(TOOLBAR_BUTTON);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, height),
        if clickable { egui::Sense::click() } else { egui::Sense::hover() },
    );
    let fill = if clickable {
        if response.hovered() { p.violet_light } else { p.violet }
    } else {
        p.raised
    };
    ui.painter()
        .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, fill.gamma_multiply(fade));
    // No border in the usual theme (the face alone), the high-contrast
    // boundary when that theme asks for one, like the experience picker.
    ui.painter().rect_stroke(
        rect,
        ui.visuals().widgets.inactive.corner_radius,
        crate::ui::widgets::border_stroke(p, egui::Stroke::NONE),
        egui::StrokeKind::Inside,
    );
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    let left = rect.left() + SIDE;
    if saving {
        let center = egui::pos2(left + ICON / 2.0, rect.center().y);
        egui::Spinner::new()
            .size(ICON)
            .color(ink)
            .paint_at(ui, egui::Rect::from_center_size(center, Vec2::splat(ICON)));
    } else if let Some(texture) = crate::ui::icons::global("device-floppy-filled") {
        ui.painter().image(
            texture.id(),
            egui::Rect::from_center_size(egui::pos2(left + ICON / 2.0, rect.center().y), Vec2::splat(ICON)),
            uv,
            ink,
        );
    }
    ui.painter()
        .galley(egui::pos2(left + ICON + GAP, rect.center().y - galley.size().y / 2.0), galley, ink);
    if clickable && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, clickable, label));
    response
}

/// The script controls at the toolbar's far end: the experience picker
/// left of the pause, reset and save buttons, all 24 points tall. Reset
/// restarts the script without touching the source, like
/// LLLiveLSLEditor::onReset (indra/newview/llpreviewscript.cpp), so it
/// needs neither source permissions nor running info; the running icon
/// pauses a running script and resumes a stopped one.
/// The left edge of the painted controls, for the header width measure.
fn controls(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, actions: &mut Vec<Action>) -> f32 {
    let mut leftmost = ui.cursor().right();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Right to left, so the first widget lands far right: save, reset,
        // pause, and the experience picker left of them.
        let saveable = e.can_save();
        let save_label = aurora_i18n::tr!("common-save").to_string();
        let saving = e.saving.is_some();
        let save = ui.add_enabled_ui(saveable, |ui| save_button(ui, p, &save_label, saving));
        // The inner response is the button's own, exact rect.
        e.tools.control_save = Some(save.inner.rect);
        leftmost = save.inner.rect.left();
        if save.inner.clicked() && saveable {
            actions.extend(e.save());
        }
        let recompilable = e.can_compile();
        if bare_icon_button(
            ui,
            p,
            "hammer",
            aurora_i18n::tr!("script-recompile"),
            recompilable,
            false,
            TOOLBAR_BUTTON,
        ) && recompilable
        {
            actions.extend(e.recompile());
        }
        if e.target.object.is_nil() {
            return;
        }
        let resettable = e.can_reset && e.saving.is_none();
        if bare_icon_button(ui, p, "reload", aurora_i18n::tr!("script-reset"), resettable, false, TOOLBAR_BUTTON) && resettable {
            actions.push(Action::Reset(e.target));
        }
        let pausing = e.running.unwrap_or(false);
        let switchable = e.can_edit && e.running.is_some() && e.saving.is_none();
        if bare_icon_button(
            ui,
            p,
            if pausing { "player-pause-filled" } else { "player-play-filled" },
            if pausing {
                aurora_i18n::tr!("script-pause")
            } else {
                aurora_i18n::tr!("script-resume")
            },
            switchable,
            pausing,
            TOOLBAR_BUTTON,
        ) && switchable
        {
            actions.push(Action::Running {
                target: e.target,
                running: !pausing,
            });
        }
        if e.experience.show(ui, p, e.can_edit && e.loaded && e.saving.is_none())
            && let Some(request) = e.experience.begin()
        {
            actions.push(Action::Experiences { request, target: e.target });
        }
        leftmost = ui.cursor().left();
    });
    leftmost
}

/// The height of `status_bar`: its row and the room its face keeps around it.
const STATUS_BAR: f32 = 30.0;

/// The engines a script can run on, in the menu's order.
const ENGINES: [aurora_net::scripts::CompileTarget; 4] = [
    aurora_net::scripts::CompileTarget::Mono,
    aurora_net::scripts::CompileTarget::Lsl2,
    aurora_net::scripts::CompileTarget::LslLuau,
    aurora_net::scripts::CompileTarget::Luau,
];

/// The engine's name on the status bar.
fn engine_label(target: aurora_net::scripts::CompileTarget) -> String {
    use aurora_net::scripts::CompileTarget;
    match target {
        CompileTarget::Mono => aurora_i18n::tr!("script-target-mono"),
        CompileTarget::Lsl2 => aurora_i18n::tr!("script-target-lsl2"),
        CompileTarget::LslLuau => aurora_i18n::tr!("script-target-lsl-luau"),
        CompileTarget::Luau => aurora_i18n::tr!("script-target-luau"),
    }
    .to_string()
}

/// A status bar control without face or border: small muted text that
/// brightens under the pointer.
fn plain_face(ui: &mut egui::Ui, p: &Palette) {
    let widgets = &mut ui.visuals_mut().widgets;
    for visuals in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        visuals.bg_fill = egui::Color32::TRANSPARENT;
        visuals.weak_bg_fill = egui::Color32::TRANSPARENT;
        visuals.bg_stroke = egui::Stroke::NONE;
    }
    widgets.inactive.fg_stroke.color = p.muted;
    for visuals in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        visuals.fg_stroke.color = p.ink;
    }
    ui.visuals_mut().override_text_color = Some(p.muted);
    ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
}

/// A dropdown that reads as its word on the bar: no face, no border, its
/// text brighter under the pointer, the theme's own face for the menu it
/// opens. `width` is the room its word takes.
fn plain_dropdown(ui: &mut egui::Ui, p: &Palette, id: &str, width: f32, text: &str, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let popup: egui::Style = ui.style().as_ref().clone();
    ui.scope(|ui| {
        plain_face(ui, p);
        ui.spacing_mut().button_padding.x = 3.0;
        // The stock caret fills icon_width whatever the text: size it to
        // the bar's own small text instead.
        ui.spacing_mut().icon_width = egui::TextStyle::Small.resolve(ui.style()).size;
        egui::ComboBox::from_id_salt(id)
            .width(width)
            .selected_text(text.to_owned())
            .popup_style(egui::style::StyleModifier::from(popup))
            .show_ui(ui, add)
            .response
    })
    .inner
}

/// The width of the bar's small text for `text`, and its chevron.
fn word_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Small.resolve(ui.style());
    ui.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER).size().x) + 22.0
}

/// Whether the Source/Preprocessed view switch applies: LSL scripts
/// only (a Lua script is never preprocessed), and only when the
/// preprocessor is on or a preprocessed text is at hand.
fn view_switch_applies(e: &Editor, settings: &ScriptSettings) -> bool {
    !e.lua() && (settings.preprocessor || e.tools.has_processed || e.tools.processed)
}

/// The narrowest width either split pane renders at.
const SPLIT_MIN_W: f32 = 200.0;
/// The split divider's hit width between the panes.
const DIVIDER_W: f32 = 8.0;
/// Height of the caret-path row inside the bottom of the source frame.
const PATH_ROW_H: f32 = 22.0;
/// Room inside one path step on each side of its text.
const PATH_PAD: f32 = 6.0;
/// Room for the joined edge between steps.
const PATH_SEP_W: f32 = 10.0;

/// The caret-path row inside the bottom of the text editor frame
/// (spanning full width under both the code and the minimap): the
/// container the script lives in (its object's or folder's name,
/// when known), the script's name, then the header of each block
/// enclosing the caret
/// (the top-level function enclosing it for SLua), outermost first —
/// plus, at the right end, the Source/Preprocessed switch and the
/// read-only lock. The right controls are measured first; the path is
/// then planned against the width they leave: dropped outer blocks
/// fold into a "…" dropdown in the middle, and when even that is not
/// enough the container, the innermost block and finally the name
/// shrink (middle-elided) until the path fits the width left. The row has no face of its own:
/// it sits on the editor's background under a faint edge-to-edge rule
/// and reserves its height out of the editor and minimap above it.
fn path_row(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, id: Id, settings: &ScriptSettings) {
    let ctx = ui.ctx().clone();
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), PATH_ROW_H), egui::Sense::hover());
    e.tools.path_rect = Some(row);
    // Faint rule edge-to-edge inside the source frame.
    ui.painter().hline(row.x_range(), row.top() + 0.5, surface_stroke(p));
    if row.width() < 48.0 {
        return;
    }
    let font = egui::TextStyle::Small.resolve(ui.style());
    let measure = |ui: &mut egui::Ui, text: &str| {
        ui.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
                .size()
                .x
        })
    };

    // The analysis of the shown text, rebuilt only when the text, the
    // processed flag or the language changed (see `Tools`).
    let processed = e.tools.processed;
    let lua = e.lua();
    let crumb_t0 = editor_timing_on().then(std::time::Instant::now);
    let fresh = e
        .tools
        .breadcrumb_cache
        .as_ref()
        .is_some_and(|cache| cache.is_fresh(if processed { &e.tools.processed_source } else { &e.source }, processed, lua));
    if !fresh {
        let shown = if processed { &e.tools.processed_source } else { &e.source };
        // Reuse the shared tokenization of the shown text instead of
        // lexing it a second time for the path analysis.
        let tokens = shared_tokens(&mut e.tools.lex_cache, shown, lua);
        let lexed: std::sync::Arc<[super::syntax::Lexed]> = std::sync::Arc::from(super::syntax::lexed_tokens(&tokens, shown));
        let mut cache = e.tools.breadcrumb_cache.take();
        let refreshed = cache.as_mut().is_some_and(|c| c.refresh(shown, processed, lua, &lexed));
        e.tools.breadcrumb_cache = Some(if refreshed {
            cache.expect("just refreshed")
        } else {
            super::breadcrumb::Cache::build_lexed(shown, processed, lua, lexed.clone())
        });
    }
    if let Some(t0) = crumb_t0 {
        e.tools.timing.crumb += t0.elapsed();
    }
    // The caret straight from the field's own state: `tools.position`
    // only refreshes on frames where the field reports a cursor, and
    // the row must not lag a click or a view switch behind it.
    let caret = {
        let shown = if processed { &e.tools.processed_source } else { &e.source };
        egui::TextEdit::load_state(ui.ctx(), visible_id(id, processed))
            .and_then(|state| state.cursor.char_range())
            .map_or(e.tools.position, |range| editing::position(shown, range.primary.index.0))
    };
    e.tools.position = caret;
    let steps = e.tools.breadcrumb_cache.as_ref().expect("just rebuilt").path_at(caret.0, caret.1);

    // The right-hand controls first: the view switch (both words, or
    // one dropdown reading the current view when the row is too
    // narrow for both) and the read-only lock.
    let gap_x = ui.spacing().item_spacing.x;
    let lock_applies = e.loaded && !e.can_edit;
    let edge_pad = if lock_applies { 8.0 } else { 0.0 };
    let left_pad = 8.0;
    let lock_w = if lock_applies { 18.0 } else { 0.0 };
    let switch_applies = view_switch_applies(e, settings);
    let source_word = aurora_i18n::tr!("script-tab-source");
    let processed_word = aurora_i18n::tr!("script-tab-processed");
    let word_room = |width: f32| width + 16.0;
    let source_word_w = measure(ui, source_word);
    let processed_word_w = measure(ui, processed_word);
    let both_w = word_room(source_word_w) + word_room(processed_word_w);
    let current_word_w = if processed { processed_word_w } else { source_word_w };
    let caret_w = 16.0;
    let dropdown_w = word_room(current_word_w) + caret_w;
    let right_total = |switch_w: f32| -> f32 { switch_w + lock_w + if switch_w > 0.0 && lock_applies { gap_x } else { 0.0 } };
    // The tightest room the path plans with: the script name's icon
    // and at least 48pt of its text.
    let min_name_step_w = 2.0 * PATH_PAD + 12.0 + 4.0 + 48.0;
    let use_both = switch_applies && row.width() - left_pad - edge_pad - right_total(both_w) - gap_x >= min_name_step_w;
    let switch_w = if !switch_applies {
        0.0
    } else if use_both {
        both_w
    } else {
        dropdown_w
    };
    let right_w = right_total(switch_w);
    let path_avail = (row.width() - left_pad - edge_pad - right_w - if right_w > 0.0 { gap_x } else { 0.0 }).max(0.0);

    // Middle-elide a text to `max_w`: keep both ends around an
    // ellipsis, so a long name or header still reads from both sides.
    let middle_elide = |ui: &mut egui::Ui, text: &str, max_w: f32| -> String {
        if measure(ui, text) <= max_w {
            return text.to_owned();
        }
        let ell_w = measure(ui, "…");
        if max_w <= ell_w {
            return "…".to_owned();
        }
        let avail = max_w - ell_w;
        let head_budget = avail / 2.0;
        let tail_budget = avail - head_budget;
        let chars: Vec<char> = text.chars().collect();
        let fits_prefix = |ui: &mut egui::Ui, count: usize, budget: f32| {
            let s: String = chars[..count].iter().collect();
            measure(ui, &s) <= budget
        };
        let mut head = 0;
        let mut hi = chars.len();
        while head < hi {
            let mid = (head + hi).div_ceil(2);
            if fits_prefix(ui, mid, head_budget) {
                head = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut tail = 0;
        let mut hi = chars.len() - head;
        while tail < hi {
            let mid = (tail + hi).div_ceil(2);
            let s: String = chars[chars.len() - mid..].iter().collect();
            if measure(ui, &s) <= tail_budget {
                tail = mid;
            } else {
                hi = mid - 1;
            }
        }
        format!(
            "{}…{}",
            chars[..head].iter().collect::<String>(),
            chars[chars.len() - tail..].iter().collect::<String>()
        )
    };

    // Plan the path against what the right end left, shrinking in
    // stages until it fits: fold outer blocks under the "…" chip,
    // drop the name to its floor, shrink the container, shrink the
    // innermost block, and only then let the name go below its floor
    // (or the container go entirely). The plan always fits
    // `path_avail`: whatever remains is middle-elided at its width.
    let name_full_w = measure(ui, &e.name);
    let name_step_w = |text_w: f32| 2.0 * PATH_PAD + 12.0 + 4.0 + text_w;
    let has_container = !e.container.is_empty();
    let container_full_w = if has_container { measure(ui, &e.container) } else { 0.0 };
    let step_text_ws: Vec<f32> = steps.iter().map(|step| measure(ui, &step.text)).collect();
    let chip_w = 2.0 * PATH_PAD + measure(ui, "…");
    const MIN_NAME_TW: f32 = 48.0;
    const MIN_CONTAINER_TW: f32 = 24.0;
    const MIN_LAST_TW: f32 = 16.0;
    let plan_total = |keep_from: usize, chip: bool, name_tw: f32, container_tw: f32, last_tw: Option<f32>| -> f32 {
        let elements = usize::from(has_container) + 1 + usize::from(chip) + (steps.len() - keep_from);
        let kept: f32 = (keep_from..steps.len())
            .map(|i| {
                let tw = if i + 1 == steps.len() {
                    last_tw.unwrap_or(step_text_ws[i])
                } else {
                    step_text_ws[i]
                };
                2.0 * PATH_PAD + tw
            })
            .sum();
        let container = if has_container { name_step_w(container_tw) } else { 0.0 };
        container + name_step_w(name_tw) + kept + if chip { chip_w } else { 0.0 } + PATH_SEP_W * elements.saturating_sub(1) as f32
    };
    let fits = |total: f32| total <= path_avail + 0.5;
    // (keep_from, chip, name text width, container text width, innermost text width)
    let mut planned: Option<(usize, bool, f32, f32, Option<f32>)> = None;
    // Every stage keeps at least the innermost step: folding all of
    // them into the chip hides where the caret is, which shrinking
    // the container or the innermost step avoids.
    let last_keep_from = steps.len().saturating_sub(1);
    for name_tw in [name_full_w, MIN_NAME_TW] {
        for keep_from in 0..=last_keep_from {
            let chip = keep_from > 0;
            if fits(plan_total(keep_from, chip, name_tw, container_full_w, None)) {
                planned = Some((keep_from, chip, name_tw, container_full_w, None));
                break;
            }
        }
        if planned.is_some() {
            break;
        }
    }
    if planned.is_none() && has_container {
        // The name at its floor and the container shrunk to the room
        // left (down to its own floor), keeping the most blocks.
        for keep_from in 0..=last_keep_from {
            let chip = keep_from > 0;
            let without_container_text = plan_total(keep_from, chip, MIN_NAME_TW, 0.0, None) - name_step_w(0.0) - PATH_SEP_W;
            let container_tw = path_avail - without_container_text - name_step_w(0.0);
            if (MIN_CONTAINER_TW..container_full_w).contains(&container_tw) {
                planned = Some((keep_from, chip, MIN_NAME_TW, container_tw, None));
                break;
            }
        }
    }
    if planned.is_none() && !steps.is_empty() {
        // Only the innermost block left, shrunk to the room the
        // name's floor, the chip and a floored container leave.
        let keep_from = steps.len() - 1;
        let chip = keep_from > 0;
        let container_tw = if has_container { MIN_CONTAINER_TW } else { 0.0 };
        let without_last = plan_total(keep_from, chip, MIN_NAME_TW, container_tw, Some(0.0)) - 2.0 * PATH_PAD;
        let last_tw = path_avail - without_last;
        if last_tw >= MIN_LAST_TW {
            planned = Some((
                keep_from,
                chip,
                MIN_NAME_TW,
                container_tw,
                Some(last_tw.min(step_text_ws[step_text_ws.len() - 1])),
            ));
        }
    }
    let (keep_from, chip_shown, name_text_w, container_tw, last_tw) = planned.unwrap_or_else(|| {
        // Last resort: the container (shrunk, or dropped when there
        // is no room for even a sliver of it) and the name alone,
        // cut to what there is — still fitting `path_avail`.
        if has_container {
            let room = path_avail - name_step_w(MIN_NAME_TW) - PATH_SEP_W - name_step_w(0.0);
            if room >= 8.0 {
                (steps.len(), false, MIN_NAME_TW, room.min(container_full_w), None)
            } else {
                (steps.len(), false, (path_avail - name_step_w(0.0)).max(0.0), 0.0, None)
            }
        } else {
            (steps.len(), false, (path_avail - name_step_w(0.0)).max(0.0), 0.0, None)
        }
    });
    let container_shown = has_container && container_tw > 0.0;

    // What is drawn, left to right: the container and the name (never
    // jump targets), the folded chip holding the dropped outer blocks,
    // then each kept block. The innermost block reads lit, the rest
    // muted. A shrunk text is middle-elided and offers its full text
    // on hover.
    enum Crumb {
        Container,
        Name,
        Chip,
        Block,
    }
    let mut crumbs: Vec<(Crumb, f32, String, egui::Color32, Option<usize>, Option<String>)> = Vec::new();
    let container_icon = if e.target.object.is_nil() { "folder-filled" } else { "cube" };
    let name_icon = if lua { "Inv_Script_Luau_Link" } else { "Inv_Script_Link" };
    let name_tint = if e.running == Some(true) { p.teal } else { p.muted };
    let name_color = if steps.is_empty() { p.ink } else { p.muted };
    if container_shown {
        let shrunk = container_tw < container_full_w - 0.5;
        crumbs.push((
            Crumb::Container,
            name_step_w(container_tw),
            if shrunk {
                middle_elide(ui, &e.container, container_tw)
            } else {
                e.container.clone()
            },
            p.muted,
            None,
            shrunk.then(|| e.container.clone()),
        ));
    }
    let name_shrunk = name_text_w < name_full_w - 0.5;
    crumbs.push((
        Crumb::Name,
        name_step_w(name_text_w),
        if name_shrunk {
            middle_elide(ui, &e.name, name_text_w)
        } else {
            e.name.clone()
        },
        name_color,
        None,
        name_shrunk.then(|| e.name.clone()),
    ));
    if chip_shown {
        crumbs.push((Crumb::Chip, chip_w, "…".to_string(), p.muted, None, None));
    }
    for index in keep_from..steps.len() {
        let step = &steps[index];
        let color = if index + 1 == steps.len() { p.ink } else { p.muted };
        let tw = if index + 1 == steps.len() {
            last_tw.unwrap_or(step_text_ws[index])
        } else {
            step_text_ws[index]
        };
        let shrunk = tw < step_text_ws[index] - 0.5;
        crumbs.push((
            Crumb::Block,
            2.0 * PATH_PAD + tw,
            if shrunk {
                middle_elide(ui, &step.text, tw)
            } else {
                step.text.clone()
            },
            color,
            Some(step.line),
            shrunk.then(|| step.text.clone()),
        ));
    }

    let painter = ui.painter().clone();
    let mut jump_to: Option<usize> = None;
    let mut x = row.left();
    let cy = row.center().y;
    let crumbs_len = crumbs.len();
    for (at, (crumb, width, text, color, line, hover)) in crumbs.into_iter().enumerate() {
        let rect = egui::Rect::from_min_size(egui::pos2(x, row.top()), Vec2::new(width, PATH_ROW_H));
        let clickable = line.is_some()
            || matches!(crumb, Crumb::Chip)
            || (matches!(crumb, Crumb::Container) && (!e.target.object.is_nil() || !e.container_folder.is_nil()));
        let resp = ui.interact(
            rect,
            id.with(("path_step", at, line.unwrap_or(usize::MAX))),
            if clickable { egui::Sense::click() } else { egui::Sense::hover() },
        );
        let active = at + 1 == crumbs_len;
        let (active_fill, active_color) = bar_control_colors(p, true, active, resp.hovered());
        let color = if active { active_color } else { color };
        // The active step's face reaches back to the centre of the
        // chevron before it, so the selection reads as one tab joined
        // to that chevron (the chevron is redrawn over the fill below).
        // It ends at its own text: the row's remaining space stays
        // plain, as it does after the last muted step.
        let mut face = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(rect.right() + if at + 1 < crumbs_len { PATH_SEP_W } else { 0.0 }, rect.bottom()),
        );
        if active && at > 0 {
            face.min.x -= PATH_SEP_W / 2.0;
        }
        painter.rect_filled(face, 0.0, active_fill.unwrap_or_else(|| p.raised.gamma_multiply(0.24)));
        if active && at > 0 {
            let mid = rect.left() - PATH_SEP_W / 2.0;
            painter.line(
                vec![
                    egui::pos2(mid - 3.0, row.top()),
                    egui::pos2(mid + 3.0, cy),
                    egui::pos2(mid - 3.0, row.bottom()),
                ],
                egui::Stroke::new(1.0, p.muted_dim),
            );
        }
        if resp.hovered() && clickable {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let mut text_from = rect.left() + PATH_PAD;
        // The final tab visually begins at the preceding chevron's centre,
        // not at its rectangular hit area's left edge.
        if at > 0 && at + 1 == crumbs_len {
            text_from -= PATH_SEP_W / 4.0;
        }
        let crumb_icon = match crumb {
            Crumb::Container => Some((container_icon, p.muted)),
            Crumb::Name => Some((name_icon, name_tint)),
            Crumb::Chip | Crumb::Block => None,
        };
        if let Some((icon, tint)) = crumb_icon {
            crate::ui::sheet::icon_at(ui, icon, egui::pos2(text_from + 6.0, cy), 12.0, tint);
            text_from += 16.0;
        }
        if let Some(hover) = &hover {
            resp.clone().on_hover_text(hover.clone());
        }
        let text_room = (rect.right() - text_from - PATH_PAD).max(0.0);
        let galley = egui::WidgetText::from(RichText::new(text.as_str()).color(color)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            text_room,
            font.clone(),
        );
        crate::ui::widgets::paint_row_text(&painter, galley, text_from, cy, color);
        match &crumb {
            Crumb::Block => {
                if resp.clicked() {
                    jump_to = line;
                }
            }
            Crumb::Chip => {
                let folded: Vec<&super::breadcrumb::Step> = steps[..keep_from].iter().collect();
                let tip = folded.iter().map(|step| step.text.as_str()).collect::<Vec<_>>().join(" › ");
                resp.clone().on_hover_text(tip);
                let mut picked: Option<usize> = None;
                menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    for step in &folded {
                        if menu::item(ui, p, "code", &step.text) {
                            picked = Some(step.line);
                        }
                    }
                });
                if picked.is_some() {
                    jump_to = picked;
                }
            }
            Crumb::Container => {
                // An object script's crumb selects the object; an
                // inventory script's opens its folder (the editors'
                // frame loop picks by `container_folder`).
                if resp.clicked() {
                    e.tools.container_pick = true;
                }
            }
            Crumb::Name => {}
        }
        x += width;
        if at + 1 < crumbs_len {
            let mid = x + PATH_SEP_W / 2.0;
            painter.line(
                vec![
                    egui::pos2(mid - 3.0, row.top()),
                    egui::pos2(mid + 3.0, cy),
                    egui::pos2(mid - 3.0, row.bottom()),
                ],
                egui::Stroke::new(1.0, p.muted_dim),
            );
            x += PATH_SEP_W;
        }
    }

    // The view switch and the lock at the right end, the lock last.
    let mut view_pick: Option<bool> = None;
    let mut sx = row.right() - edge_pad - right_w;
    if switch_applies {
        if use_both {
            for (value, word, word_w) in [(false, source_word, source_word_w), (true, processed_word, processed_word_w)] {
                let width = word_room(word_w);
                let rect = egui::Rect::from_min_size(egui::pos2(sx, row.top()), Vec2::new(width, PATH_ROW_H));
                let resp = ui.interact(rect, id.with(("path_view", value)), egui::Sense::click());
                let (fill, color) = bar_control_colors(p, true, processed == value, resp.hovered());
                if let Some(fill) = fill {
                    painter.rect_filled(rect, 0.0, fill);
                }
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let galley = ui.painter().layout_no_wrap(word.to_owned(), font.clone(), color);
                let left = rect.center().x - word_w / 2.0;
                crate::ui::widgets::paint_row_text(&painter, galley, left, cy, color);
                if resp.clicked() {
                    view_pick = Some(value);
                }
                sx += width;
            }
            if lock_applies {
                sx += gap_x;
            }
        } else {
            let rect = egui::Rect::from_min_size(egui::pos2(sx, row.top()), Vec2::new(switch_w, PATH_ROW_H));
            let resp = ui.interact(rect, id.with("path_view"), egui::Sense::click());
            painter.rect_filled(rect, 0.0, p.raised);
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let word = if processed { processed_word } else { source_word };
            let galley = ui.painter().layout_no_wrap(word.to_owned(), font.clone(), p.violet_light);
            let text_area = (switch_w - caret_w).max(0.0);
            let left = rect.left() + (text_area - current_word_w).max(0.0) / 2.0;
            crate::ui::widgets::paint_row_text(&painter, galley, left, cy, p.violet_light);
            crate::ui::sheet::icon_at(
                ui,
                "chevron-down",
                egui::pos2(rect.right() - caret_w / 2.0 - 1.0, cy),
                10.0,
                p.violet_light,
            );
            menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                if menu::check(ui, p, "code", source_word, !processed, true) {
                    view_pick = Some(false);
                }
                if menu::check(ui, p, "code", processed_word, processed, true) {
                    view_pick = Some(true);
                }
            });
            sx += switch_w + if lock_applies { gap_x } else { 0.0 };
        }
    }
    if lock_applies {
        let rect = egui::Rect::from_min_size(egui::pos2(sx, row.top()), Vec2::new(lock_w, PATH_ROW_H));
        let resp = ui.interact(rect, id.with("path_lock"), egui::Sense::hover());
        crate::ui::sheet::icon_at(ui, "lock-filled", rect.center(), 14.0, p.warn);
        resp.on_hover_text(aurora_i18n::tr!("script-read-only"));
    }

    if let Some(value) = view_pick {
        e.tools.processed = value;
    }
    if let Some(line) = jump_to {
        // The goto-line dialog's plumbing: caret to the start of the
        // step's header line, in this editor's own text field only.
        let shown = if e.tools.processed { &e.tools.processed_source } else { &e.source };
        let at = editing::line_cursor(shown, line, 0);
        editing::select(&ctx, visible_id(id, e.tools.processed), at..at, true);
        e.tools.scroll_to_cursor = true;
    }
}

/// Height of the document tab bar over the editor toolbar.
const DOCUMENT_TAB_H: f32 = 26.0;
/// Height of the output console's drag handle on its top edge.
const CONSOLE_HANDLE_H: f32 = 14.0;
const DOCUMENT_TAB_GAP: f32 = 4.0;
/// The widest script name a tab measures whole; longer names truncate
/// (the full name stays on the tab's hover text).
const DOCUMENT_TAB_NAME_MAX: f32 = 160.0;

/// One open script as its tab shows it, taken before the selected
/// document renders mutably (the caller owns the documents).
pub(super) struct TabInfo {
    pub(super) target: aurora_net::scripts::ScriptTarget,
    pub(super) name: String,
    pub(super) dirty: bool,
    /// An SLua script (its tab carries the moon glyph; an LSL
    /// script carries the code file's).
    pub(super) lua: bool,
}

/// Everything the document tab bar keeps between frames, owned by
/// the editors: its scroll offset and the rects it last drew (for the
/// tests and the demo pointer), the tab being dragged, whether the
/// selected tab is to be revealed at the next drawing, and the
/// measured tab widths (a rename, a dirty dot or a font change
/// re-measures that tab, never the whole bar).
#[derive(Default)]
pub(super) struct TabBarState {
    pub(super) scroll: f32,
    pub(super) rects: std::collections::HashMap<aurora_net::scripts::ScriptTarget, egui::Rect>,
    pub(super) close_rects: std::collections::HashMap<aurora_net::scripts::ScriptTarget, egui::Rect>,
    pub(super) bar_rect: Option<egui::Rect>,
    /// The viewport this bar drew in last: the viewer's own, or the
    /// window's own when it stands outside (outside.rs). The bar's
    /// rects are in that viewport's points, and a tab drag started
    /// there reads its pointer there (the viewer's pass sees none).
    pub(super) os_viewport: egui::ViewportId,
    viewport: Option<egui::Rect>,
    pub(super) scroll_left: Option<egui::Rect>,
    pub(super) scroll_right: Option<egui::Rect>,
    tab_search: String,
    /// Reveal the selected tab at the next drawing, once: set when
    /// the selection changes, so chevron scrolling is not fought
    /// back to the selected tab every frame.
    pub(super) reveal: bool,
    widths: std::collections::HashMap<aurora_net::scripts::ScriptTarget, (String, bool, egui::FontId, f32)>,
}

/// One window's split view: two documents side by side in the one
/// window, the left pane being the window's selected tab and this
/// record's document the right pane's. Session state only, never
/// persisted: each pane owns its tab list (the window's for the
/// left, this record's for the right), as separate windows do.
pub(super) struct SplitState {
    /// The right pane's own tab list, like a window's: every document
    /// of the window sits in exactly one pane's list.
    pub(super) tabs: Vec<aurora_net::scripts::ScriptTarget>,
    /// The right pane's tabs as last built for its bar.
    pub(super) tab_infos: Vec<TabInfo>,
    /// The document the right pane shows (one of `tabs`).
    pub(super) right: aurora_net::scripts::ScriptTarget,
    /// The left pane's share of the two panes' combined width.
    pub(super) ratio: f32,
    /// Whether the right pane is the active one (its document takes
    /// tab loads, the console, the status bar and the search).
    pub(super) right_active: bool,
    /// The right pane's own tab bar state (scroll and rects), kept
    /// apart from the left bar's so the two bars never share rects.
    pub(super) tabs_state: TabBarState,
}

impl SplitState {
    pub(super) fn new(right: aurora_net::scripts::ScriptTarget) -> Self {
        Self {
            tabs: vec![right],
            tab_infos: Vec::new(),
            right,
            ratio: 0.5,
            right_active: true,
            tabs_state: TabBarState::default(),
        }
    }
}

/// The output console panel's retained state, kept by the editors
/// and drawn by every editor window: folded or open, the line filter,
/// whether every object's lines show or only the shown script's
/// object's, and the rect it last drew (for the tests and the demo
/// pointer).
pub(super) struct ConsolePanelState {
    pub(super) open: bool,
    pub(super) all: bool,
    pub(super) problems: bool,
    pub(super) filter: String,
    /// The filter popup below its icon is open; closing it clears
    /// the filter.
    pub(super) filter_open: bool,
    pub(super) rect: Option<egui::Rect>,
    /// Pointer travel accumulated by the splitter drag this frame,
    /// applied to the stored height at the next frame's start (see
    /// `body`): applying it in the panel's own frame would grow the
    /// panel against a source sized for the old height, and the
    /// window would keep the excess for good.
    pub(super) pending_height_delta: f32,
}

impl Default for ConsolePanelState {
    fn default() -> Self {
        Self {
            open: true,
            all: true,
            problems: false,
            filter: String::new(),
            filter_open: false,
            rect: None,
            pending_height_delta: 0.0,
        }
    }
}

/// What a click in the output console asked for.
pub(super) enum ConsolePick {
    /// Empty the console.
    Clear,
    /// Show the script a line names, at the source line it names.
    OpenAt(aurora_net::scripts::ScriptTarget, Option<usize>, usize, bool),
}

/// What a click on the document tab bar asked for.
pub(super) enum TabPick {
    /// A tab was picked to show, and whether the pick came from the
    /// right pane's bar (it loads into the right pane).
    Select(aurora_net::scripts::ScriptTarget, bool),
    Close(aurora_net::scripts::ScriptTarget),
    CloseOthers(aurora_net::scripts::ScriptTarget),
    CloseAll,
    /// Detach this tab into a window of its own.
    Detach(aurora_net::scripts::ScriptTarget),
    /// Split this tab to the window's right pane (shown there).
    SplitRight(aurora_net::scripts::ScriptTarget),
}

/// A tab being dragged (kept by the editors, across windows): where
/// it was picked up, how far into it the pointer grabbed, its width,
/// the place it would take now among the tabs without it, and —
/// once torn out of its own bar — the window it hovers and a
/// snapshot for painting it there.
#[derive(Clone)]
pub(super) struct TabDrag {
    pub(super) target: aurora_net::scripts::ScriptTarget,
    pub(super) grab_dx: f32,
    pub(super) grab_dy: f32,
    pub(super) width: f32,
    pub(super) from: usize,
    pub(super) from_window: usize,
    /// Picked up from the right pane's bar (its rects answer the drop).
    pub(super) from_right: bool,
    /// The viewport the press started in: the drag's pointer input
    /// (and its bar rects' points) live there, not in the viewer's.
    pub(super) viewport: egui::ViewportId,
    pub(super) insert_at: usize,
    pub(super) torn_off: bool,
    pub(super) over_window: Option<usize>,
    pub(super) name: String,
    pub(super) dirty: bool,
    pub(super) lua: bool,
}

fn tab_icon(painter: &egui::Painter, name: &str, fallback: &str, center: egui::Pos2, size: f32, color: egui::Color32) {
    if let Some(texture) = crate::ui::icons::global(name) {
        painter.image(
            texture.id(),
            egui::Rect::from_center_size(center, Vec2::splat(size)),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            color,
        );
    } else {
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            fallback,
            egui::FontId::proportional(size),
            color,
        );
    }
}

/// Paint one document tab at `rect`: the selected one's panel fill
/// joined to the source panel below, the kind glyph, the dirty dot in
/// the warning colour, the truncated name, and — only on the hovered
/// or selected tab — the close cross.
#[allow(clippy::too_many_arguments)]
fn paint_document_tab(
    painter: &egui::Painter,
    p: &Palette,
    font: &egui::FontId,
    e: &TabInfo,
    w: f32,
    rect: egui::Rect,
    radius: egui::CornerRadius,
    panel_fill: egui::Color32,
    sel: bool,
    hovered: bool,
    close_hovered: bool,
    is_dragged: bool,
    close: egui::Rect,
    ui: &mut egui::Ui,
) {
    // The tab rect already runs down to the source panel below, so
    // the content centres on the whole joined face. Rounded at the
    // top only: the selected tab carries the panel's own fill, no
    // rule under it, and joins the panel it shows.
    let fill_rect = rect;
    let mut top_radius = radius;
    top_radius.sw = 0;
    top_radius.se = 0;
    if sel {
        painter.rect_filled(fill_rect, top_radius, panel_fill);
        // The source panel's own border up the tab's sides and across
        // its top, ending at the panel's top edge: one shared outline
        // around tab and panel, visible against the panel fill inside
        // it. The stroke's bottom segment is covered back over with
        // the fill, so the panel's own top border (the same stroke,
        // on that edge line) is removed beneath the selected tab after
        // the source panel is painted.
        let stroke = surface_stroke(p);
        painter.rect_stroke(fill_rect, top_radius, stroke, egui::StrokeKind::Inside);
        // Between the side strokes only: covering the full width
        // would take the side borders' bottom tips with it, leaving
        // them a hair above the panel's top line.
        let cover = egui::Rect::from_min_max(
            egui::pos2(fill_rect.left() + stroke.width, fill_rect.bottom() - stroke.width),
            egui::pos2(fill_rect.right() - stroke.width, fill_rect.bottom()),
        );
        painter.rect_filled(cover, 0.0, panel_fill);
    } else if hovered {
        painter.rect_filled(fill_rect, top_radius, p.raised.gamma_multiply(0.25));
    }
    if is_dragged {
        painter.rect_stroke(fill_rect, top_radius, egui::Stroke::new(1.0, p.ink), egui::StrokeKind::Inside);
    }
    let ink = if sel || hovered { p.ink } else { p.muted };
    let pad_in = 10.0;
    let mut left = rect.left() + pad_in;
    if e.dirty {
        painter.circle_filled(egui::pos2(left + 4.0, rect.center().y), 3.5, p.warn);
        left += 14.0;
    }
    tab_icon(
        painter,
        if e.lua { "Inv_Script_Luau_Link" } else { "Inv_Script_Link" },
        if e.lua { "☾" } else { "▤" },
        egui::pos2(left + 6.0, rect.center().y),
        12.0,
        p.muted,
    );
    left += 18.0;
    let name_w = (w - pad_in - if e.dirty { 14.0 } else { 0.0 } - 18.0 - 6.0 - 18.0 - 8.0).max(0.0);
    let galley = egui::WidgetText::from(e.name.as_str()).into_galley(ui, Some(egui::TextWrapMode::Truncate), name_w, font.clone());
    crate::ui::widgets::paint_row_text(painter, galley, left, rect.center().y, ink);
    if sel || hovered {
        if close_hovered {
            painter.rect_filled(close, ui.visuals().widgets.inactive.corner_radius, p.raised);
        }
        tab_icon(painter, "x", "×", close.center(), 11.0, if close_hovered { p.ink } else { p.muted });
    }
}

/// The carried tab torn out of its bar, following the pointer over
/// the desktop as well as over a bar: painted on a foreground layer
/// after every window has drawn, since a bar's own painter is
/// clipped to its window. The bar under the pointer paints its own
/// preview at the pointer; this covers everywhere else, so the tab
/// never vanishes mid-drag.
pub(super) fn paint_tab_drag_preview(
    ctx: &egui::Context,
    p: &Palette,
    d: &TabDrag,
    panel_fill: egui::Color32,
    targets: &[(Option<egui::Rect>, Option<egui::Rect>)],
) {
    let Some(pointer) = ctx.input(|i| i.pointer.interact_pos()) else {
        return;
    };
    let rect = egui::Rect::from_min_size(
        egui::pos2(pointer.x - d.grab_dx, pointer.y - d.grab_dy),
        Vec2::new(d.width, DOCUMENT_TAB_H - 6.0),
    );
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("script_tab_drag_preview"),
    ));
    // The pane half the drop would land on, lit under the carried tab.
    for &(left, right) in targets {
        let highlight = match right {
            Some(right) if right.contains(pointer) => Some(right),
            _ if left.is_some_and(|left| left.contains(pointer)) => {
                let left = left.expect("checked above");
                Some(match right {
                    Some(_) => left,
                    None => {
                        let mid = left.center().x;
                        if pointer.x >= mid {
                            egui::Rect::from_min_max(egui::pos2(mid, left.top()), left.max)
                        } else {
                            egui::Rect::from_min_max(left.min, egui::pos2(mid, left.bottom()))
                        }
                    }
                })
            }
            _ => None,
        };
        if let Some(rect) = highlight {
            painter.rect_filled(rect, 0.0, p.raised.gamma_multiply(0.35));
            painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.5, p.violet_light), egui::StrokeKind::Inside);
        }
    }
    let radius = ctx.global_style().visuals.window_corner_radius;
    let mut top_radius = radius;
    top_radius.sw = 0;
    top_radius.se = 0;
    painter.rect_filled(rect, top_radius, panel_fill);
    let stroke = surface_stroke(p);
    painter.rect_stroke(rect, top_radius, stroke, egui::StrokeKind::Inside);
    let cover = egui::Rect::from_min_max(
        egui::pos2(rect.left() + stroke.width, rect.bottom() - stroke.width),
        egui::pos2(rect.right() - stroke.width, rect.bottom()),
    );
    painter.rect_filled(cover, 0.0, panel_fill);
    let mut left = rect.left() + 10.0;
    if d.dirty {
        painter.circle_filled(egui::pos2(left + 4.0, rect.center().y), 3.5, p.warn);
        left += 14.0;
    }
    tab_icon(
        &painter,
        if d.lua { "Inv_Script_Luau_Link" } else { "Inv_Script_Link" },
        if d.lua { "☾" } else { "▤" },
        egui::pos2(left + 6.0, rect.center().y),
        12.0,
        p.muted,
    );
    left += 18.0;
    let name_w = (d.width - 10.0 - if d.dirty { 14.0 } else { 0.0 } - 18.0 - 6.0 - 18.0 - 8.0).max(0.0);
    let font = ctx
        .global_style()
        .override_font_id
        .clone()
        .unwrap_or_else(|| egui::FontId::proportional(12.0));
    let mut name = d.name.clone();
    while !name.is_empty() && ctx.fonts_mut(|f| f.layout_no_wrap(name.clone(), font.clone(), egui::Color32::PLACEHOLDER).size().x) > name_w
    {
        name.pop();
    }
    let galley = ctx.fonts_mut(|f| f.layout_no_wrap(name, font, egui::Color32::PLACEHOLDER));
    crate::ui::widgets::paint_row_text(&painter, galley, left, rect.center().y, p.ink);
}

/// The document tabs under the toolbar: one tab per open script, in the
/// order they were opened, with the selected one lit like the shared tab
/// strips (`widgets::tabs`) and a dot on an unsaved one. The bar scrolls
/// sideways when the tabs overflow (the chevrons at its right end); a
/// selection change reveals its tab once, after which the offset is
/// the user's own. The tab rects are handed back through `state` for
/// the tests and the demo pointer. Only the click is reported: the
/// caller owns selection.
pub(super) fn document_tabs(
    ui: &mut egui::Ui,
    p: &Palette,
    tabs: &[TabInfo],
    selected: &Option<aurora_net::scripts::ScriptTarget>,
    // The window's active tab (the active pane's shown document),
    // for hiding its redundant "split to the right" menu entry.
    active_tab: Option<aurora_net::scripts::ScriptTarget>,
    state: &mut TabBarState,
    drag: &mut Option<TabDrag>,
    group: usize,
    panel_fill: egui::Color32,
    right_pane: bool,
) -> Option<TabPick> {
    state.rects.clear();
    state.close_rects.clear();
    state.scroll_left = None;
    state.scroll_right = None;
    state.viewport = None;
    state.os_viewport = ui.ctx().viewport_id();
    // A tab reaped mid-drag (its save-close acknowledgement) must not
    // leave the carried index pointing at another tab: in its own
    // bar re-derive it from the carried target, or drop the drag
    // if it is gone. Only the origin bar does this: with per-pane
    // bars, the other pane's bar legitimately lacks the carried tab.
    if drag.as_ref().is_some_and(|d| d.from_window == group && d.from_right == right_pane) {
        match tabs.iter().position(|t| t.target == drag.as_ref().expect("drag checked").target) {
            Some(i) => {
                let d = drag.as_mut().expect("drag checked");
                d.from = i;
                d.insert_at = d.insert_at.min(tabs.len().saturating_sub(1));
            }
            None => *drag = None,
        }
    }
    let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), DOCUMENT_TAB_H), egui::Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }
    state.bar_rect = Some(bar);
    let radius = ui.visuals().window_corner_radius;
    // No band of its own: the strip sits on the window face, grounded
    // by the selected tab's fill against the source panel below.
    let font = crate::ui::widgets::control_font(ui, 12.0);
    let dot_w = 14.0;
    state.widths.retain(|t, _| tabs.iter().any(|x| x.target == *t));
    let mut widths = Vec::with_capacity(tabs.len());
    let mut truncated = Vec::with_capacity(tabs.len());
    for e in tabs {
        let full = match state
            .widths
            .get(&e.target)
            .filter(|(name, dirty, known_font, _)| name == &e.name && *dirty == e.dirty && known_font == &font)
            .map(|(_, _, _, full)| *full)
        {
            Some(full) => full,
            None => {
                let full = ui.fonts_mut(|f| f.layout_no_wrap(e.name.clone(), font.clone(), egui::Color32::PLACEHOLDER).size().x);
                state.widths.insert(e.target, (e.name.clone(), e.dirty, font.clone(), full));
                full
            }
        };
        truncated.push(full > DOCUMENT_TAB_NAME_MAX);
        widths.push(10.0 + if e.dirty { dot_w } else { 0.0 } + 18.0 + full.min(DOCUMENT_TAB_NAME_MAX) + 6.0 + 18.0 + 8.0);
    }
    let collides: Vec<bool> = tabs.iter().map(|t| tabs.iter().filter(|o| o.name == t.name).count() > 1).collect();
    let pad = 0.0;
    let gaps = DOCUMENT_TAB_GAP * tabs.len().saturating_sub(1) as f32;
    let total: f32 = widths.iter().sum::<f32>() + gaps + pad * 2.0;
    let chevron_w = 22.0;
    let list_w = 24.0;
    let chevrons = total > bar.width() - list_w;
    let view_w = (bar.width() - pad * 2.0 - list_w - if chevrons { chevron_w * 2.0 + DOCUMENT_TAB_GAP } else { 0.0 }).max(1.0);
    let max_scroll = (total - pad * 2.0 - view_w).max(0.0);
    state.scroll = state.scroll.clamp(0.0, max_scroll);
    // Reveal the selected tab only when the selection just changed
    // (the caller sets `reveal`): chevron scrolling is the user's
    // own from then on, never fought back to the selected tab.
    if std::mem::take(&mut state.reveal)
        && let Some(want) = selected
    {
        let mut at = pad;
        for (e, w) in tabs.iter().zip(&widths) {
            if e.target == *want {
                if at < state.scroll {
                    state.scroll = at;
                } else if at + w > state.scroll + view_w {
                    state.scroll = at + w - view_w;
                }
                break;
            }
            at += w + DOCUMENT_TAB_GAP;
        }
        state.scroll = state.scroll.clamp(0.0, max_scroll);
    }
    if chevrons && ui.rect_contains_pointer(bar) {
        let delta = ui.input(|input| input.smooth_scroll_delta);
        let amount = if delta.x != 0.0 { delta.x } else { delta.y };
        if amount != 0.0 {
            state.scroll = (state.scroll - amount).clamp(0.0, max_scroll);
            ui.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
        }
    }
    // Tabs paint and take clicks only in the reserved viewport: the
    // chevrons at the bar's right end own the rest of the track.
    // The selected tab's face runs from the strip down to the source
    // panel's top edge, joining them: the layout gap below the bar,
    // known this frame (a previous frame's measured top lags a
    // dragged window by a frame and the tabs shake), plus one
    // stroke width past the panel's top edge: the tab's border is
    // stroked inside its rect, so ending the rect on that edge
    // leaves the side borders a hair above the panel's top line.
    // The panel paints over the extra width (same fill, its own top
    // line across), leaving the sides meeting the line cleanly.
    let attach_bottom = bar.bottom() + ui.spacing().item_spacing.y + surface_stroke(p).width;
    let control_center_y = (bar.top() + 3.0 + attach_bottom) / 2.0;
    let view_rect = egui::Rect::from_min_max(bar.min, egui::pos2(bar.left() + pad + view_w, bar.bottom()));
    state.viewport = Some(view_rect);
    // Where each tab stands in opening order, before any drag: the
    // place a carried tab would take is counted against these centres.
    let mut base_lefts = Vec::with_capacity(tabs.len());
    {
        let mut at = bar.left() + pad - state.scroll;
        for w in &widths {
            base_lefts.push(at);
            at += w + DOCUMENT_TAB_GAP;
        }
    }
    // The carried tab's place: in its own bar while it is only
    // being reordered there, in the bar under the pointer once it
    // is torn out of its own (the pointer leaving the bar tears
    // it off, coming back puts it back).
    if let Some(d) = drag.as_mut()
        && let Some(pointer) = ui.ctx().input(|i| i.pointer.interact_pos())
    {
        if d.from_window == group {
            // Only leaving the bar up or down tears the tab out:
            // dragging past either end is an ordinary reorder.
            d.torn_off = pointer.y < bar.top() - 4.0 || pointer.y > bar.bottom() + 4.0;
            if !d.torn_off {
                d.over_window = Some(group);
                // The carried width, not this bar's `widths[d.from]`:
                // in the other pane's bar that index names this bar's
                // tab, not the carried one (and may not exist at all).
                let centre = pointer.x - d.grab_dx + d.width / 2.0;
                let mut before = 0;
                for (i, t) in tabs.iter().enumerate() {
                    if t.target != d.target && base_lefts[i] + widths[i] / 2.0 < centre {
                        before += 1;
                    }
                }
                d.insert_at = before;
            }
        } else if d.torn_off && bar.contains(pointer) {
            d.over_window = Some(group);
            let centre = pointer.x - d.grab_dx + d.width / 2.0;
            let mut before = 0;
            for (i, _) in tabs.iter().enumerate() {
                if base_lefts[i] + widths[i] / 2.0 < centre {
                    before += 1;
                }
            }
            d.insert_at = before;
        }
    }
    // While a tab is carried the others close ranks behind it (it is
    // painted last, under the pointer) and a line shows its place.
    // In another window's bar the carried tab is not among the tabs
    // at all: only the line (and the preview below) shows.
    let drag_target = drag.as_ref().filter(|d| d.from_window == group).map(|d| d.target);
    let order: Vec<usize> = (0..tabs.len()).filter(|&i| Some(tabs[i].target) != drag_target).collect();
    let pointer_x = ui.ctx().input(|i| i.pointer.interact_pos()).map(|pos| pos.x);
    // The paint clip reaches the source panel's top: the selected
    // tab's face attaches there, below the bar's own rect.
    let paint_clip = egui::Rect::from_min_max(view_rect.min, egui::pos2(view_rect.right(), attach_bottom));
    let painter = ui.painter().with_clip_rect(paint_clip);
    let mut pick = None;
    let mut x = bar.left() + pad - state.scroll;
    let insert_at = drag.as_ref().and_then(|d| {
        let show = d.over_window == Some(group) && (!d.torn_off || d.from_window != group);
        show.then_some(d.insert_at)
    });
    let mut flow_count = 0;
    let mut line_x: Option<f32> = None;
    for &index in &order {
        let e = &tabs[index];
        let w = &widths[index];
        if line_x.is_none() && insert_at == Some(flow_count) {
            line_x = Some(x - DOCUMENT_TAB_GAP / 2.0);
        }
        // Down to the source panel's top: the face the content
        // centres on is the joined tab, not the strip alone (the
        // hit test still clips to the bar's viewport below).
        let tab = egui::Rect::from_min_size(egui::pos2(x, bar.top() + 3.0), Vec2::new(*w, attach_bottom - bar.top() - 3.0));
        state.rects.insert(e.target, tab);
        let sel = selected.as_ref() == Some(&e.target);
        let visible = tab.intersect(view_rect);
        let mut hovered = false;
        if visible.width() >= 8.0 {
            let mut resp = ui.interact(
                visible,
                egui::Id::unique(("script_document_tab", e.target.object, e.target.item, right_pane)),
                egui::Sense::click_and_drag(),
            );
            hovered = resp.hovered();
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, sel, e.name.clone()));
            if collides[index] {
                let kind: &str = if e.lua {
                    aurora_i18n::tr!("script-tab-kind-lua")
                } else {
                    aurora_i18n::tr!("script-tab-kind-lsl")
                };
                resp = resp.on_hover_text(aurora_i18n::tr!("script-tab-kind-name", name = e.name.as_str(), kind = kind));
            } else if truncated[index] {
                resp = resp.on_hover_text(e.name.clone());
            }
            menu::context_menu(&resp, p, |ui| {
                if menu::item(ui, p, "x", aurora_i18n::tr!("script-tab-close")) && pick.is_none() {
                    pick = Some(TabPick::Close(e.target));
                }
                if active_tab != Some(e.target)
                    && menu::item(ui, p, "columns-2", aurora_i18n::tr!("script-tab-split-right"))
                    && pick.is_none()
                {
                    pick = Some(TabPick::SplitRight(e.target));
                }
                if menu::item_if(ui, p, "files", aurora_i18n::tr!("script-tab-close-others"), tabs.len() > 1) && pick.is_none() {
                    pick = Some(TabPick::CloseOthers(e.target));
                }
                if menu::item_if(ui, p, "unlink", aurora_i18n::tr!("script-tab-detach"), tabs.len() > 1) && pick.is_none() {
                    pick = Some(TabPick::Detach(e.target));
                }
                if menu::item(ui, p, "stack-2", aurora_i18n::tr!("script-tab-close-all")) && pick.is_none() {
                    pick = Some(TabPick::CloseAll);
                }
            });
            if resp.drag_started_by(egui::PointerButton::Primary) {
                // The drop is resolved centrally once every window
                // has drawn (see Editors::resolve_tab_drop): which
                // bar is under the pointer decides reorder, move
                // or detach.
                // From the press origin, not the current pointer:
                // egui reports the drag started on a later move, by
                // which the pointer may already be off this tab
                // (in another window entirely).
                let (grab_dx, grab_dy) = ui.ctx().input(|i| {
                    i.pointer
                        .press_origin()
                        .or_else(|| i.pointer.interact_pos())
                        .map_or((0.0, 0.0), |pos| {
                            (
                                (pos.x - base_lefts[index]).clamp(0.0, *w),
                                (pos.y - (bar.top() + 3.0)).clamp(0.0, DOCUMENT_TAB_H - 6.0),
                            )
                        })
                });
                *drag = Some(TabDrag {
                    target: e.target,
                    grab_dx,
                    grab_dy,
                    width: *w,
                    from: index,
                    from_window: group,
                    from_right: right_pane,
                    viewport: ui.ctx().viewport_id(),
                    insert_at: index,
                    torn_off: false,
                    over_window: Some(group),
                    name: e.name.clone(),
                    dirty: e.dirty,
                    lua: e.lua,
                });
                if !sel && pick.is_none() {
                    pick = Some(TabPick::Select(e.target, right_pane));
                }
            }
            if resp.clicked() && !sel && pick.is_none() {
                pick = Some(TabPick::Select(e.target, right_pane));
            }
        }
        let close = egui::Rect::from_center_size(egui::pos2(tab.right() - 8.0 - 9.0, tab.center().y), Vec2::splat(18.0));
        state.close_rects.insert(e.target, close);
        let close_visible = close.intersect(view_rect);
        let mut close_hovered = false;
        // The cross exists only on the hovered or selected tab: no
        // invisible hit target sits on an inactive one. Hover here is
        // geometric, not the tab response's: over the cross itself
        // egui reports the tab unhovered (the cross is on top), which
        // would take the cross away from under the pointer.
        let pointer_in_tab = ui
            .ctx()
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|pos| visible.contains(pos));
        let hovered = hovered || pointer_in_tab;
        if (sel || hovered) && close_visible.width() >= 8.0 {
            let resp = ui.interact(
                close_visible,
                egui::Id::unique(("script_document_tab_close", e.target.object, e.target.item, right_pane)),
                egui::Sense::click(),
            );
            close_hovered = resp.hovered();
            let resp = resp.on_hover_text(aurora_i18n::tr!("script-tab-close"));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, aurora_i18n::tr!("script-tab-close")));
            if resp.clicked() && pick.is_none() {
                pick = Some(TabPick::Close(e.target));
            }
        }
        paint_document_tab(
            &painter,
            p,
            &font,
            e,
            *w,
            tab,
            radius,
            panel_fill,
            sel,
            hovered,
            close_hovered,
            false,
            close,
            ui,
        );
        x += w + DOCUMENT_TAB_GAP;
        flow_count += 1;
    }
    // The carried tab, last and under the pointer: in its own bar
    // the others have closed ranks and it previews clamped to the
    // bar; torn out, the bar it hovers previews it at the pointer
    // instead, and its own bar previews it over the window body
    // (no insertion line there).
    // The drop itself is resolved centrally after every window has
    // drawn (Editors::resolve_tab_drop).
    if let Some(d) = drag.as_ref().cloned() {
        if d.from_window == group && d.from_right == right_pane {
            if !d.torn_off {
                let e = &tabs[d.from];
                let w = widths[d.from];
                if line_x.is_none() && insert_at == Some(flow_count) {
                    line_x = Some(x - DOCUMENT_TAB_GAP / 2.0);
                }
                if let Some(line) = line_x {
                    painter.rect_filled(
                        egui::Rect::from_min_size(egui::pos2(line - 1.0, bar.top() + 3.0), Vec2::new(2.0, DOCUMENT_TAB_H - 6.0)),
                        0.0,
                        p.ink,
                    );
                }
                let fx = pointer_x
                    .map(|px| (px - d.grab_dx).clamp(bar.left(), (bar.right() - w).max(bar.left())))
                    .unwrap_or(base_lefts[d.from]);
                let rect = egui::Rect::from_min_size(egui::pos2(fx, bar.top() + 3.0), Vec2::new(w, attach_bottom - bar.top() - 3.0));
                state.rects.insert(e.target, rect);
                let close = egui::Rect::from_center_size(egui::pos2(rect.right() - 8.0 - 9.0, rect.center().y), Vec2::splat(18.0));
                state.close_rects.insert(e.target, close);
                let sel = selected.as_ref() == Some(&e.target);
                let mut hovered = false;
                let visible = rect.intersect(view_rect);
                if visible.width() >= 8.0 {
                    let resp = ui.interact(
                        visible,
                        egui::Id::unique(("script_document_tab", e.target.object, e.target.item, right_pane)),
                        egui::Sense::click_and_drag(),
                    );
                    hovered = resp.hovered();
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, sel, e.name.clone()));
                    if collides[d.from] {
                        let kind: &str = if e.lua {
                            aurora_i18n::tr!("script-tab-kind-lua")
                        } else {
                            aurora_i18n::tr!("script-tab-kind-lsl")
                        };
                        resp.on_hover_text(aurora_i18n::tr!("script-tab-kind-name", name = e.name.as_str(), kind = kind));
                    } else if truncated[d.from] {
                        resp.on_hover_text(e.name.clone());
                    }
                }
                paint_document_tab(
                    &painter, p, &font, e, w, rect, radius, panel_fill, sel, hovered, false, true, close, ui,
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            // Torn out of this bar: the carried tab still follows
            // the pointer over this window's body, clipped to the
            // window. (Over the desktop the viewer's own pass paints
            // it; a window outside has no such pass, and this paint
            // is what it gets while the pointer is over it.)
            if d.torn_off
                && let Some(pointer) = ui.ctx().input(|i| i.pointer.interact_pos())
            {
                let info = TabInfo {
                    target: d.target,
                    name: d.name.clone(),
                    dirty: d.dirty,
                    lua: d.lua,
                };
                let rect = egui::Rect::from_min_size(
                    egui::pos2(pointer.x - d.grab_dx, pointer.y - d.grab_dy),
                    Vec2::new(d.width, DOCUMENT_TAB_H - 6.0),
                );
                let preview_painter = ui.painter().with_clip_rect(ui.clip_rect());
                paint_document_tab(
                    &preview_painter,
                    p,
                    &font,
                    &info,
                    d.width,
                    rect,
                    radius,
                    panel_fill,
                    false,
                    false,
                    false,
                    true,
                    rect,
                    ui,
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        } else if (d.torn_off || d.from_right != right_pane) && d.over_window == Some(group) {
            if let Some(line) = line_x {
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(egui::pos2(line - 1.0, bar.top() + 3.0), Vec2::new(2.0, DOCUMENT_TAB_H - 6.0)),
                    0.0,
                    p.ink,
                );
            }
            if let Some(pointer) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                let info = TabInfo {
                    target: d.target,
                    name: d.name.clone(),
                    dirty: d.dirty,
                    lua: d.lua,
                };
                let rect = egui::Rect::from_min_size(
                    egui::pos2(pointer.x - d.grab_dx, pointer.y - d.grab_dy),
                    Vec2::new(d.width, DOCUMENT_TAB_H - 6.0),
                );
                let preview_painter = ui.painter().with_clip_rect(ui.clip_rect());
                paint_document_tab(
                    &preview_painter,
                    p,
                    &font,
                    &info,
                    d.width,
                    rect,
                    radius,
                    panel_fill,
                    false,
                    false,
                    false,
                    true,
                    rect,
                    ui,
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        }
    }
    if chevrons {
        // Outside the tabs' viewport clipping, over the track's end.
        let painter = ui.painter();
        let mut at = bar.right() - pad - list_w - chevron_w * 2.0 - DOCUMENT_TAB_GAP;
        for (left_side, icon, fallback, tip) in [
            (true, "chevron-left", "‹", aurora_i18n::tr!("script-tabs-scroll-left")),
            (false, "chevron-right", "›", aurora_i18n::tr!("script-tabs-scroll-right")),
        ] {
            let rect = egui::Rect::from_center_size(
                egui::pos2(at + chevron_w / 2.0, control_center_y),
                Vec2::new(chevron_w, DOCUMENT_TAB_H - 6.0),
            );
            if left_side {
                state.scroll_left = Some(rect);
            } else {
                state.scroll_right = Some(rect);
            }
            let enabled = if left_side { state.scroll > 0.0 } else { state.scroll < max_scroll };
            let resp = ui.interact(
                rect,
                egui::Id::unique((if left_side { "script_tabs_left" } else { "script_tabs_right" }, right_pane)),
                if enabled { egui::Sense::click() } else { egui::Sense::hover() },
            );
            if resp.hovered() && enabled {
                painter.rect_filled(rect, radius, p.raised);
            }
            tab_icon(
                painter,
                icon,
                fallback,
                rect.center(),
                13.0,
                if enabled { p.ink } else { p.muted_dim },
            );
            let resp = resp.on_hover_text(tip);
            if enabled && resp.clicked() {
                state.scroll = if left_side {
                    (state.scroll - view_w).max(0.0)
                } else {
                    (state.scroll + view_w).min(max_scroll)
                };
            }
            at += chevron_w + DOCUMENT_TAB_GAP;
        }
    }
    let list_rect = egui::Rect::from_center_size(
        egui::pos2(bar.right() - pad - list_w / 2.0, control_center_y),
        Vec2::new(list_w, DOCUMENT_TAB_H - 6.0),
    );
    let response = ui.interact(
        list_rect,
        egui::Id::unique(("script_tab_list", group, right_pane)),
        egui::Sense::click(),
    );
    if response.hovered() {
        ui.painter().rect_filled(list_rect, radius, p.raised);
    }
    tab_icon(ui.painter(), "chevron-down", "⌄", list_rect.center(), 13.0, p.ink);
    let response = response.on_hover_text(aurora_i18n::tr!("script-tab-list"));
    let open = menu::dropdown_placed(
        &response,
        p,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        Some((egui::RectAlign::BOTTOM_END, 0.0)),
        |ui| {
            ui.set_min_width(220.0);
            ui.add(egui::TextEdit::singleline(&mut state.tab_search).hint_text(aurora_i18n::tr!("common-search")));
            let query = state.tab_search.to_lowercase();
            crate::ui::scroll_area::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                for tab in tabs.iter().filter(|tab| tab.name.to_lowercase().contains(&query)) {
                    let icon = if tab.lua { "Inv_Script_Luau_Link" } else { "Inv_Script_Link" };
                    if menu::item(ui, p, icon, &tab.name) {
                        pick = Some(TabPick::Select(tab.target, right_pane));
                        ui.close();
                    }
                }
            });
        },
    );
    if !open {
        state.tab_search.clear();
    }
    pick
}

/// What a row of the strip over the source reports.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StripRow {
    /// The editor's current status word.
    Word,
    /// The source is over the size the server accepts.
    TooLarge,
    /// The item gives no modify right.
    ReadOnly,
    /// The running state is still unknown.
    Waiting,
}

/// The readable parts of a compiler diagnostic: its message without the
/// "(line, column)" prefix and severity word, and the place to show muted
/// beside it. No location the parser can read means no parts to show.
fn diagnostic_parts(error: &str) -> Option<(String, String)> {
    let (line, column) = editing::error_location(error)?;
    let after = error.split_once(')')?.1.trim().trim_start_matches(':').trim();
    let message = match after.split_once(':') {
        Some((head, tail)) if matches!(head.trim().to_ascii_uppercase().as_str(), "ERROR" | "WARNING" | "WARN" | "CRITICAL") => tail.trim(),
        _ => after,
    };
    if message.is_empty() {
        return None;
    }
    Some((
        message.to_string(),
        aurora_i18n::tr!("script-top-diag-location", line = line as i64, column = column as i64).to_string(),
    ))
}

/// One diagnostic row of the strip, aligned under the summary text (the
/// danger triangle there is the only one): the readable message in the
/// ordinary foreground, its place muted with a jump cue, the whole
/// original line on hover. A row that cannot jump only hovers, so clicks
/// pass through it to the source below. Returns (clicked, put_away).
fn strip_diag_row(ui: &mut egui::Ui, p: &Palette, error: &str, first: bool) -> (bool, bool) {
    let mut clicked = false;
    let mut put_away = false;
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let reserve = if first { 24.0 } else { 0.0 };
            let main_width = (ui.available_width() - reserve).max(40.0);
            ui.allocate_ui_with_layout(
                Vec2::new(main_width, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    // The summary's icon slot, empty here, keeps the texts aligned.
                    ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::hover());
                    match diagnostic_parts(error) {
                        Some((message, place)) => {
                            let place_w = ui.fonts_mut(|fonts| {
                                fonts
                                    .layout_no_wrap(
                                        place.clone(),
                                        egui::TextStyle::Small.resolve(ui.style()),
                                        egui::Color32::PLACEHOLDER,
                                    )
                                    .size()
                                    .x
                            }) + 6.0
                                + 11.0
                                + 6.0;
                            let text_w = (ui.available_width() - place_w).max(30.0);
                            let msg = ui.allocate_ui_with_layout(
                                Vec2::new(text_w, 20.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(&message).small().color(p.ink))
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(error.to_string())
                                },
                            );
                            let loc = ui
                                .add(egui::Label::new(RichText::new(&place).small().color(p.muted)).sense(egui::Sense::click()))
                                .on_hover_text(error.to_string());
                            crate::ui::widgets::glyph(ui, "chevron-right", p.muted, 11.0);
                            clicked = msg.inner.clicked() || loc.clicked();
                        }
                        None => {
                            ui.add(
                                egui::Label::new(RichText::new(error).small().monospace().color(p.danger))
                                    .truncate()
                                    .sense(egui::Sense::hover()),
                            )
                            .on_hover_text(error.to_string());
                        }
                    }
                },
            );
            if first {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::ui::widgets::icon_button_sized(ui, p, "x", aurora_i18n::tr!("script-top-hide"), true, 18.0) {
                        put_away = true;
                    }
                });
            }
        },
    );
    (clicked, put_away)
}

/// The strip over the top of the source: the status word (progress, done
/// or failed), any standing condition and the diagnostics themselves
/// (clicking one lands the caret on its line), on the shared overlay.
/// It is painted into a child over the laid-out source, so appearing or
/// being put away never moves the editor; only its own controls take
/// input, the rest of the rect passes through to the source below.
fn top_strip(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, id: Id, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let Some(source_rect) = e.tools.source_rect else { return };
    if ui.is_sizing_pass() || source_rect.width() < 80.0 {
        return;
    }
    let too_large_text = aurora_i18n::tr!("script-source-too-large").to_string();
    let too_large = e.source.len() > aurora_net::scripts::MAX_SOURCE;
    let read_only = e.loaded && !e.can_edit;
    let waiting = !e.target.object.is_nil() && e.loaded && e.can_read && e.running.is_none();
    let mut rows: Vec<(StripRow, &'static str, egui::Color32, String, bool)> = Vec::new();
    if !e.status.is_empty() {
        let (icon, tint) = match e.status_tone {
            super::StatusTone::Plain => ("info-circle-filled", p.muted),
            super::StatusTone::Good => ("circle-check-filled", p.success),
            super::StatusTone::Bad => ("alert-triangle-filled", p.danger),
        };
        // A failure word reads a touch heavier than the conditions under it.
        let strong = matches!(e.status_tone, super::StatusTone::Bad);
        rows.push((StripRow::Word, icon, tint, e.status.clone(), strong));
    }
    if too_large && e.status != too_large_text {
        rows.push((StripRow::TooLarge, "alert-triangle-filled", p.danger, too_large_text, false));
    }
    if read_only {
        rows.push((
            StripRow::ReadOnly,
            "lock-filled",
            p.warn,
            aurora_i18n::tr!("script-read-only").to_string(),
            false,
        ));
    }
    if waiting {
        rows.push((
            StripRow::Waiting,
            "hourglass-filled",
            p.warn,
            aurora_i18n::tr!("script-waiting-running").to_string(),
            false,
        ));
    }
    if rows.is_empty() && e.errors.is_empty() {
        e.tools.strip_put_away = None;
        e.tools.strip_expanded_for = None;
        return;
    }
    // A new word (say/good/fail) clears this; a condition or a changed
    // diagnostic list changes the key, bringing the strip back with it.
    let key = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        e.status,
        matches!(e.status_tone, super::StatusTone::Bad),
        too_large,
        read_only,
        waiting,
        e.errors.len(),
        e.errors.first().map_or(0, String::len)
    );
    if e.tools.strip_put_away.as_deref() == Some(key.as_str()) {
        return;
    }
    let expanded = e.tools.strip_expanded_for.as_deref() == Some(key.as_str());
    // The panel never grows past the source frame: however many rows the
    // words and conditions take, the diagnostics get what height is left
    // and scroll inside it, so a short window shows no strip over its footer.
    // Collapsed, it holds the summary, the first diagnostic and the way
    // to open the whole list; opened, up to four diagnostic rows show.
    let inset = 6.0;
    let main_est: f32 = rows
        .iter()
        .map(|(kind, ..)| if *kind == StripRow::Waiting { 28.0 } else { 24.0 } + 4.0)
        .sum();
    let want_diag = if e.errors.is_empty() {
        0.0
    } else if expanded {
        (e.errors.len() as f32 * 24.0).min(96.0) + 4.0
    } else {
        24.0 + if e.errors.len() > 1 { 24.0 } else { 0.0 }
    };
    let panel_h = (10.0 + main_est + want_diag).min((source_rect.height() - inset * 2.0).max(0.0));
    // Two points of slack inside the clip on the far edges, so the
    // panel's own border and shadow are not shaved by the clip edge.
    let rect = egui::Rect::from_min_max(
        egui::pos2(source_rect.left() + inset, source_rect.top() + inset),
        egui::pos2(
            source_rect.right() - inset - 2.0,
            (source_rect.top() + inset + panel_h).min(source_rect.bottom() - inset - 2.0),
        ),
    );
    let mut put_away = false;
    let mut retry = false;
    let mut expand = false;
    let mut jump_to: Option<usize> = None;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("top_strip")
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.expand(2.0).intersect(source_rect));
    // Under the pointer the panel goes half clear, so the source lines
    // behind it stay readable; the words themselves stay fully opaque.
    // In high contrast it never fades: that palette is opaque by design.
    let hovered = ctx.input(|input| input.pointer.hover_pos().is_some_and(|pos| rect.contains(pos)));
    let panel_alpha = if hovered && !p.high_contrast { 128 } else { 255 };
    overlay_opaque(&mut child, p, egui::Margin::symmetric(8, 5), panel_alpha, |ui| {
        ui.set_width(rect.width() - 20.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        // Rows are centred across their own height: the summary at 24,
        // a condition carrying a button at the buttons' height, and the
        // diagnostics at 20 (in `strip_diag_row`).
        let btn_row_h = ui.spacing().interact_size.y.max(20.0);
        let retry_text = aurora_i18n::tr!("script-retry").to_string();
        let retry_width = ui.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    retry_text.clone(),
                    egui::TextStyle::Button.resolve(ui.style()),
                    egui::Color32::PLACEHOLDER,
                )
                .size()
                .x
        }) + 28.0;
        let mut first_row = true;
        for (kind, icon, tint, text, strong) in rows.iter() {
            let first = first_row;
            first_row = false;
            let this_h = if *kind == StripRow::Waiting { btn_row_h } else { 24.0 };
            let mut reserve = 0.0;
            if first {
                reserve += 24.0;
            }
            if *kind == StripRow::Waiting {
                reserve += retry_width + 6.0;
            }
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), this_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let main_width = (ui.available_width() - reserve).max(40.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(main_width, this_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::hover());
                            crate::ui::sheet::icon_at(ui, icon, icon_rect.center(), 14.0, *tint);
                            if *strong {
                                let small = egui::TextStyle::Small.resolve(ui.style()).size;
                                ui.add(egui::Label::new(crate::ui::sheet::semibold(ui, text, small, p.ink)).truncate())
                                    .on_hover_text(text.as_str());
                            } else {
                                ui.add(egui::Label::new(RichText::new(text).small().color(p.ink)).truncate())
                                    .on_hover_text(text.as_str());
                            }
                        },
                    );
                    if first || *kind == StripRow::Waiting {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if first && crate::ui::widgets::icon_button_sized(ui, p, "x", aurora_i18n::tr!("script-top-hide"), true, 18.0) {
                                put_away = true;
                            }
                            if *kind == StripRow::Waiting && flat_button(ui, p, &retry_text).clicked() {
                                retry = true;
                            }
                        });
                    }
                },
            );
        }
        // The diagnostics themselves, under the word. Collapsed, only the
        // first shows, with the way to open the whole list; opened, the
        // list scrolls in what height the panel has left. Clicking a
        // located one lands the caret on its line.
        if expanded {
            if !e.errors.is_empty() && ui.available_height() > 8.0 {
                let diag_h = ui.available_height();
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt((id, "top_strip_errors"))
                    .max_height(diag_h)
                    .show(ui, |ui| {
                        for (index, error) in e.errors.iter().enumerate() {
                            let first = first_row;
                            first_row = false;
                            let (clicked, away) = strip_diag_row(ui, p, error, first);
                            if clicked {
                                jump_to = Some(index);
                            }
                            if away {
                                put_away = true;
                            }
                        }
                    });
            }
        } else if let Some(error) = e.errors.first() {
            let first = first_row;
            let (clicked, away) = strip_diag_row(ui, p, error, first);
            if clicked {
                jump_to = Some(0);
            }
            if away {
                put_away = true;
            }
            if e.errors.len() > 1 {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 20.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().interact_size.y = 20.0;
                        ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::hover());
                        let label = aurora_i18n::tr!("script-top-all-errors", count = e.errors.len() as i64).to_string();
                        if ui
                            .add(egui::Button::new(RichText::new(&label).small().color(p.muted)).frame(false))
                            .clicked()
                        {
                            expand = true;
                        }
                    },
                );
            }
        }
    });
    if let Some(index) = jump_to
        && let Some(error) = e.errors.get(index).cloned()
        && let Some((line, column)) = editing::error_location(&error)
    {
        let in_source = e.tools.error_in_source.get(index).copied().unwrap_or(false);
        e.tools.processed = !in_source && e.tools.diagnostics_processed && !e.tools.processed_source.is_empty();
        // The compiler counts its lines from 1 in both languages;
        // the editor's index is one less (the LSL gutter's 0-based
        // numbering is display only, see first_line).
        let at = editing::line_cursor(
            if e.tools.processed { &e.tools.processed_source } else { &e.source },
            line.saturating_sub(1),
            column,
        );
        editing::select(&ctx, visible_id(id, e.tools.processed), at..at, true);
        e.tools.scroll_to_cursor = true;
    }
    if retry {
        actions.push(Action::QueryRunning(e.target));
    }
    if expand {
        e.tools.strip_expanded_for = Some(key.clone());
    }
    if put_away {
        e.tools.strip_put_away = Some(key);
    }
}

/// The subtle 1px edge of the editor's sunken surfaces, like the rest of
/// the viewer's fields.
pub(super) fn surface_stroke(p: &Palette) -> egui::Stroke {
    egui::Stroke::new(1.0, if p.high_contrast { p.muted_dim } else { p.raised })
}

/// A hairline between the status bar's fixed slots.
fn bar_separator(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, 16.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.muted_dim.gamma_multiply(0.40));
}

/// Consume a key press only when its modifiers are exactly `modifiers`
/// (the derived `command` mirror aside): `consume_key` matches loosely,
/// so plain Tab would otherwise take a Shift+Tab meant for a snippet.
fn take_key(ctx: &egui::Context, modifiers: egui::Modifiers, key: egui::Key) -> bool {
    ctx.input_mut(|input| {
        let mut taken = false;
        input.events.retain(|event| {
            let egui::Event::Key {
                key: pressed_key,
                modifiers: event_modifiers,
                pressed: true,
                ..
            } = event
            else {
                return true;
            };
            let mut event_modifiers = *event_modifiers;
            event_modifiers.command = false;
            let mut modifiers = modifiers;
            modifiers.command = false;
            if *pressed_key == key && event_modifiers == modifiers {
                taken = true;
                false
            } else {
                true
            }
        });
        taken
    })
}

/// Whether a zoom change now persists: on release or focus loss after a
/// change, not only when both land on the same frame (a drag changes on
/// movement frames and stops on a later release).
fn zoom_save(changed: bool, drag_stopped: bool, lost_focus: bool, pending: &mut bool) -> bool {
    if changed {
        *pending = true;
    }
    if *pending && (drag_stopped || lost_focus) {
        *pending = false;
        true
    } else {
        false
    }
}

/// Each line's (byte, char) start in `shown`, built once per paint so
/// finding a problem line costs its own length, not the whole text.
fn problem_line_starts(shown: &str) -> Vec<(usize, usize)> {
    let mut starts = vec![(0usize, 0usize)];
    for (i, (byte, c)) in shown.char_indices().enumerate() {
        if c == '\n' {
            starts.push((byte + 1, i + 1));
        }
    }
    starts
}

/// Squiggle a problem line in segments: one wavy run under each stretch
/// of non-whitespace, so the leading tabs (the indentation) and the
/// spaces between words stay unmarked. `painted` dedupes lines already
/// drawn this frame in this colour (several diagnostics can share one).
fn paint_problem_line(
    painter: &egui::Painter,
    output: &egui::text_edit::TextEditOutput,
    shown: &str,
    starts: &[(usize, usize)],
    line: usize,
    color: egui::Color32,
    painted: &mut std::collections::HashSet<(usize, egui::Color32)>,
) {
    if !painted.insert((line, color)) {
        return;
    }
    let Some(&(byte_start, char_start)) = starts.get(line) else {
        return;
    };
    let byte_end = starts.get(line + 1).map_or(shown.len(), |(byte, _)| *byte);
    let text = shown.get(byte_start..byte_end).unwrap_or_default().trim_end_matches(['\r', '\n']);
    let mut segments: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in text.chars().enumerate() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                segments.push((char_start + s, char_start + i));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        segments.push((char_start + s, char_start + text.chars().count()));
    }
    for (a, b) in segments {
        for rect in crate::ui::chat::range_rects(&output.galley, output.galley_pos, a..b) {
            // A squiggle, as an IDE draws it: a sine wave along the
            // segment, one crest every few points.
            let baseline = rect.bottom() - 2.0;
            let wave = |x: f32| baseline + ((x - rect.left()) * std::f32::consts::TAU / 6.0).sin() * 1.3;
            let mut points = Vec::new();
            let mut x = rect.left();
            while x < rect.right() {
                points.push(egui::pos2(x, wave(x)));
                x += 1.5;
            }
            points.push(egui::pos2(rect.right(), wave(rect.right())));
            if points.len() > 1 {
                painter.add(egui::Shape::line(points, egui::Stroke::new(1.0, color)));
            }
        }
    }
}

/// How many rows the Problems tab lists for this editor: its compiler
/// messages plus its live findings for the shown text.
fn problems_count(e: &Editor) -> usize {
    let shown = if e.tools.processed { &e.tools.processed_source } else { &e.source };
    e.errors.len()
        + if e.tools.live_diagnostics.matches(shown, e.lua(), e.tools.processed) {
            e.tools.live_diagnostics.diagnostics.len()
        } else {
            0
        }
}

fn live_problem_message(diagnostic: &super::live_diagnostics::Diagnostic) -> String {
    match &diagnostic.problem {
        super::live_diagnostics::Problem::Unexpected(delimiter) => {
            aurora_i18n::tr!("script-live-unexpected", delimiter = delimiter.to_string()).to_string()
        }
        super::live_diagnostics::Problem::Unclosed(delimiter) => {
            aurora_i18n::tr!("script-live-unclosed", delimiter = delimiter.to_string()).to_string()
        }
        super::live_diagnostics::Problem::Arguments { name, expected, actual } => aurora_i18n::tr!(
            "script-live-arguments",
            name = name.as_str(),
            expected = *expected as i64,
            actual = *actual as i64
        )
        .to_string(),
        super::live_diagnostics::Problem::Type { name, expected, actual } => aurora_i18n::tr!(
            "script-live-type",
            name = name.as_str(),
            expected = expected.as_str(),
            actual = actual.as_str()
        )
        .to_string(),
        super::live_diagnostics::Problem::Undeclared { name } => {
            aurora_i18n::tr!("script-live-undeclared", name = name.as_str()).to_string()
        }
    }
}

/// The zoom unit: steppers around a draggable whole-point number. Every
/// change writes the shared setting, so all editor windows follow.
fn zoom_unit(ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings, actions: &mut Vec<Action>) {
    // The bar runs right to left: plus first lands rightmost, minus last
    // leftmost, so the unit reads minus, number, plus. Tight spacing
    // inside the unit, restored for whatever follows it on the bar.
    let spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 1.0;
    let mut points = (settings.font_size.round() as i32).clamp(8, 32);
    if crate::ui::widgets::icon_button_sized(ui, p, "plus", aurora_i18n::tr!("script-status-larger-text"), points < 32, 20.0) {
        points = super::completion::zoomed(points as f32, 1) as i32;
        settings.font_size = points as f32;
        actions.push(Action::SettingsChanged);
    }
    // A fixed 44x20 slot like the steppers, so the number stays centred
    // on the bar whatever its digits, with the compile-target picker's
    // own flat, borderless face.
    let response = ui
        .scope(|ui| {
            plain_face(ui, p);
            ui.spacing_mut().button_padding = egui::vec2(3.0, 2.0);
            ui.style_mut().drag_value_text_style = egui::TextStyle::Small;
            ui.add(
                egui::DragValue::new(&mut points)
                    .range(8..=32)
                    .suffix(" pt")
                    .min_size(Vec2::new(44.0, 20.0)),
            )
        })
        .inner
        .on_hover_text(aurora_i18n::tr!("script-status-font-size"));
    if response.changed() {
        settings.font_size = points as f32;
    }
    let pending_id = Id::unique("script_zoom_pending");
    let mut pending = ui.ctx().data(|d| d.get_temp::<bool>(pending_id)).unwrap_or(false);
    if zoom_save(response.changed(), response.drag_stopped(), response.lost_focus(), &mut pending) {
        actions.push(Action::SettingsChanged);
    }
    ui.ctx().data_mut(|d| d.insert_temp(pending_id, pending));
    if crate::ui::widgets::icon_button_sized(ui, p, "minus", aurora_i18n::tr!("script-status-smaller-text"), points > 8, 20.0) {
        points = super::completion::zoomed(points as f32, -1) as i32;
        settings.font_size = points as f32;
        actions.push(Action::SettingsChanged);
    }
    ui.spacing_mut().item_spacing.x = spacing;
}

/// The strip pinned to the editor's bottom: the single window mode
/// toggle and the caret's place on the left, and on the right the zoom
/// unit, the runtime picker, the running state and the wrap and
/// minimap toggles, in fixed slots.
/// Status words and diagnostics ride over the source (`top_strip`).
/// A script source's size for the status bar: whole bytes under a
/// kilobyte, then one decimal in KB or MB (through
/// `aurora_i18n::number` in the interface's language).
fn script_size_text(bytes: usize) -> String {
    if bytes < 1024 {
        aurora_i18n::tr!("script-size-bytes", count = aurora_i18n::integer(bytes as i64))
    } else if bytes < 1024 * 1024 {
        aurora_i18n::tr!("script-size-kb", size = aurora_i18n::number(bytes as f64 / 1024.0, 1))
    } else {
        aurora_i18n::tr!("script-size-mb", size = aurora_i18n::number(bytes as f64 / (1024.0 * 1024.0), 1))
    }
}

fn status_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    _id: Id,
    settings: &mut ScriptSettings,
    actions: &mut Vec<Action>,
    console_open: &mut bool,
) {
    // With the console open the bar carries it: square top corners
    // meet the panel's sides, its top stroke closes the panel.
    let radius = if *console_open {
        egui::CornerRadius {
            nw: 0,
            ne: 0,
            ..ui.visuals().widgets.inactive.corner_radius
        }
    } else {
        ui.visuals().widgets.inactive.corner_radius
    };
    egui::Frame::new()
        .fill(p.bar)
        .stroke(surface_stroke(p))
        .corner_radius(radius)
        .inner_margin(egui::Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.add_space(1.0);
            ui.spacing_mut().interact_size.y = 20.0;
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), (STATUS_BAR - 4.0).max(20.0)),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    // Far left: the single window mode toggle (tabs, or
                    // one window per script), also in the preferences.
                    if bare_icon_button(
                        ui,
                        p,
                        "app-window-filled",
                        aurora_i18n::tr!("script-single-window-mode"),
                        true,
                        settings.single_window,
                        20.0,
                    ) {
                        settings.single_window = !settings.single_window;
                        actions.push(Action::SettingsChanged);
                    }
                    bar_separator(ui, p);
                    // Far left, after the mode toggle: the script's
                    // language, its size and its line count.
                    let muted = p.muted.lerp_to_gamma(p.ink, 0.5);
                    ui.label(
                        RichText::new(if e.lua() {
                            aurora_i18n::tr!("script-language-lua")
                        } else {
                            aurora_i18n::tr!("build-ui-contents-script-lsl")
                        })
                        .small()
                        .color(muted),
                    );
                    bar_separator(ui, p);
                    ui.label(RichText::new(script_size_text(e.source.len())).small().color(muted));
                    bar_separator(ui, p);
                    ui.label(
                        RichText::new(aurora_i18n::tr!(
                            "script-line-count",
                            count = aurora_i18n::integer(e.source.lines().count() as i64)
                        ))
                        .small()
                        .color(muted),
                    );
                    // Right to left, so the first widget lands far right:
                    // the minimap and word-wrap toggles at the far end,
                    // right of whether it runs with its dot, then the
                    // runtime picker to its left, then the zoom unit.
                    // Hairlines between the groups; one size and one
                    // colour for everything the bar says.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // The output console's toggle, far right with
                        // the other view toggles: it folds the panel
                        // under the source away or back.
                        if bare_icon_button(
                            ui,
                            p,
                            "layout-bottombar-filled",
                            aurora_i18n::tr!("script-output-title"),
                            true,
                            *console_open,
                            20.0,
                        ) {
                            *console_open = !*console_open;
                        }
                        // Whether a running state (or its Retry) is drawn:
                        // its hairlines against the toggles and the picker.
                        let has_state =
                            e.running.is_some() || e.requested_running.is_some() || (!e.target.object.is_nil() && e.loaded && e.can_read);
                        if bare_icon_button(
                            ui,
                            p,
                            "map",
                            aurora_i18n::tr!("script-status-minimap"),
                            true,
                            settings.minimap,
                            20.0,
                        ) {
                            settings.minimap = !settings.minimap;
                            actions.push(Action::SettingsChanged);
                        }
                        if bare_icon_button(
                            ui,
                            p,
                            "arrow-autofit-width-filled",
                            aurora_i18n::tr!("script-preferences-word-wrap"),
                            true,
                            settings.word_wrap,
                            20.0,
                        ) {
                            settings.word_wrap = !settings.word_wrap;
                            actions.push(Action::SettingsChanged);
                        }
                        // The hairline left of the wrap toggle,
                        // always drawn (the state group may be absent).
                        bar_separator(ui, p);
                        // Whether it runs, right of the runtime picker:
                        // placed before it here (right to left), with a
                        // hairline between them when either is drawn.
                        // An unconfirmed run or stop request reads as
                        // requested (amber), not as the state it replaces.
                        let state = match e.requested_running {
                            Some(true) => Some((p.warn, aurora_i18n::tr!("script-running-requested"))),
                            Some(false) => Some((p.warn, aurora_i18n::tr!("script-stopped-requested"))),
                            None => match e.running {
                                Some(true) => Some((p.success, aurora_i18n::tr!("script-state-running"))),
                                Some(false) => Some((p.muted, aurora_i18n::tr!("script-state-stopped"))),
                                None => None,
                            },
                        };
                        if let Some((color, state)) = state {
                            // Dot and word from one centre: a small label
                            // and the shared dot centre differently in
                            // this row, so the word sat below its dot.
                            let font = egui::TextStyle::Small.resolve(ui.style());
                            let galley = ui.fonts_mut(|f| f.layout_no_wrap(state.to_owned(), font, p.muted));
                            let spacing = ui.spacing().item_spacing.x;
                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(12.0 + spacing + galley.size().x, ui.spacing().interact_size.y),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .circle_filled(egui::pos2(rect.left() + 6.0, rect.center().y), 3.5, color);
                            crate::ui::widgets::paint_ink_left(
                                ui.painter(),
                                galley,
                                egui::pos2(rect.left() + 12.0 + spacing, rect.center().y),
                                p.muted,
                            );
                        } else if !e.target.object.is_nil() && e.loaded && e.can_read {
                            // The running state is still unknown: ask again
                            // from here too, so putting the strip over the
                            // source away never strands the save (it needs
                            // the reply) without a way to retry.
                            let clicked = ui
                                .scope(|ui| {
                                    plain_face(ui, p);
                                    ui.add(egui::Button::new(RichText::new(aurora_i18n::tr!("script-retry")).small()).frame(false))
                                })
                                .inner
                                .clicked();
                            if clicked {
                                actions.push(Action::QueryRunning(e.target));
                            }
                        }
                        if has_state {
                            bar_separator(ui, p);
                        }
                        if e.compile_failed && e.can_edit && e.saving.is_none() {
                            let mut resume_running = e.resume_running;
                            if crate::ui::widgets::checkbox(ui, p, &mut resume_running, aurora_i18n::tr!("script-run-after-compile"))
                                .changed()
                            {
                                e.set_resume_running(resume_running);
                            }
                        }
                        ui.add_enabled_ui(
                            e.can_edit && e.loaded && e.saving.is_none() && (e.target.object.is_nil() || e.running.is_some()),
                            |ui| {
                                compile_target(ui, p, e);
                            },
                        )
                        .response
                        .on_hover_text(aurora_i18n::tr!("script-target-hint"));
                        bar_separator(ui, p);
                        // The caret's line and column, left of the zoom
                        // unit at the right group's left end.
                        ui.label(
                            RichText::new(aurora_i18n::tr!(
                                "script-position",
                                line = (e.tools.position.0 + e.first_line()) as i64,
                                column = (e.tools.position.1 + e.first_line()) as i64
                            ))
                            .small()
                            .color(p.muted.lerp_to_gamma(p.ink, 0.5)),
                        );
                        bar_separator(ui, p);
                        zoom_unit(ui, p, settings, actions);
                    });
                },
            );
        });
}

/// A console line's time, as the clock shows it.
fn console_time(time: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(time).format("%H:%M:%S").to_string()
}

/// The output console under the source: a resizable panel of what
/// the shown script's object said and what the editor reported,
/// oldest first, stuck to the bottom. Its top edge drags its height
/// (kept in the settings); the header scopes it to this object or to
/// every object, filters it, copies the shown lines and clears it.
/// A line that names a script opens it at the line it names.
fn console_panel(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    settings: &mut ScriptSettings,
    state: &mut ConsolePanelState,
    lines: &std::collections::VecDeque<super::ConsoleEntry>,
    max_h: f32,
) -> Option<ConsolePick> {
    // The drag handle row on the panel's top edge: a thin strip
    // between the source and the panel, dragged by the pointer's
    // per-frame movement. The panel hangs below the handle, so
    // moving up grows it: the travel accumulates here and `body`
    // applies it (clamped to what fits above the footer) at the
    // next frame's start, as a settings change each frame it moves.
    let row_h = CONSOLE_HANDLE_H;
    // No layout spacing around the handle row or the panel: the
    // console starts right under the source (the source's height
    // already reserves exactly this row and panel, see body).
    let spacing_y = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), egui::Sense::hover());
    ui.spacing_mut().item_spacing.y = spacing_y;
    let handle_resp = ui.interact(row, id.with("script_console_splitter"), egui::Sense::drag());
    let grip_color = if handle_resp.hovered() || handle_resp.dragged() {
        p.violet_light
    } else {
        p.muted.gamma_multiply(0.5)
    };
    let grip = egui::Rect::from_center_size(row.center(), Vec2::new(48.0, 2.0));
    ui.painter()
        .rect_filled(grip, ui.visuals().widgets.inactive.corner_radius, grip_color);
    // Accumulate only: `body` applies the travel at the next
    // frame's start, clamped to that frame's room, before the
    // source height is reserved (see `pending_height_delta`).
    let delta = ui.input(|input| input.pointer.delta().y);
    if handle_resp.dragged() && delta != 0.0 {
        state.pending_height_delta += delta;
    }
    handle_resp.on_hover_cursor(egui::CursorIcon::ResizeVertical);

    let needle = state.filter.trim().to_lowercase();
    let visible: Vec<&super::ConsoleEntry> = lines
        .iter()
        .filter(|entry| {
            (state.all || entry.object == e.target.object || entry.target == Some(e.target))
                && (needle.is_empty() || entry.from.to_lowercase().contains(&needle) || entry.text.to_lowercase().contains(&needle))
        })
        .collect();

    let mut pick = None;
    let panel_h = settings.console_height_px().min(max_h);

    ui.spacing_mut().item_spacing.y = 0.0;
    // The panel docks flush under the handle and nests into the
    // status bar below: top and side strokes at the bar's own
    // width, rounded top corners, and the bottom segment covered back
    // over below so the bar's top stroke closes it (as the
    // source's top stroke closes a tab). The title aligns with the
    // left inset used by the editor controls.
    let editor_radius = ui.visuals().window_corner_radius;
    let output_radius = egui::CornerRadius {
        nw: editor_radius.sw,
        ne: editor_radius.se,
        ..egui::CornerRadius::ZERO
    };
    let framed = egui::Frame::new()
        .fill(settings.color(ColorRole::Background, p))
        .stroke(surface_stroke(p))
        .corner_radius(output_radius)
        .inner_margin(egui::Margin {
            left: 8,
            right: 8,
            top: 3,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = spacing_y;
            // The frame is the dragged height, whatever the lines
            // fill: resizing moves the handle, the panel's bottom
            // (and the status bar under it) stays put. Its stroke
            // sits outside this height; the caller reserves it.
            let inner_h = (panel_h - 12.0).max(24.0);
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), inner_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(ui.available_width());
                    // The frame takes the dragged height even when
                    // the lines fill only part of it (an empty
                    // console, one line): sized to its content
                    // alone, the shortfall would sit as a gap
                    // under the status bar.
                    ui.set_min_height(inner_h);
                    let inner_top = ui.cursor().top();
                    // The header is just the title and its icons:
                    // the filter field lives in a popup under the
                    // filter icon (closing it clears the filter),
                    // and the scope is the icon beside that one.
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        // Slightly above the small style, so the
                        // title reads as the panel's heading next
                        // to the 20pt icon buttons.
                        let title_size = ui.style().text_styles.get(&egui::TextStyle::Small).map_or(11.0, |font| font.size) + 2.0;
                        // Flat titles, as the Output heading was before
                        // Problems joined it: the current view is strong,
                        // the other muted, with no tab face or pill.
                        for (title, problems) in [
                            (aurora_i18n::tr!("script-output-title"), false),
                            (aurora_i18n::tr!("script-problems-title"), true),
                        ] {
                            let text = RichText::new(title).size(title_size);
                            let text = if state.problems == problems {
                                text.strong()
                            } else {
                                text.color(p.muted)
                            };
                            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                                state.problems = problems;
                            }
                        }
                        // The Problems count, only when there is anything
                        // to list: plain text in the severity's colour
                        // (red once a compiler message is among them),
                        // never a pill. Output carries no count: a
                        // scrollback total changes meaning with the
                        // filter and scope, and nobody acts on it.
                        let count = problems_count(e);
                        if count > 0 {
                            let severity = if e.errors.is_empty() { p.warn } else { p.danger };
                            ui.label(RichText::new(aurora_i18n::integer(count as i64)).size(title_size).color(severity));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if bare_icon_button(ui, p, "x", aurora_i18n::tr!("common-close"), true, false, 20.0) {
                                state.open = false;
                            }
                            if !state.problems {
                                if bare_icon_button(
                                    ui,
                                    p,
                                    "copy-filled",
                                    aurora_i18n::tr!("common-copy"),
                                    !visible.is_empty(),
                                    false,
                                    20.0,
                                ) {
                                    let mut text = String::new();
                                    for entry in &visible {
                                        if !text.is_empty() {
                                            text.push('\n');
                                        }
                                        text.push_str(&format!("{} {}: {}", console_time(entry.time), entry.from, entry.text));
                                    }
                                    ui.ctx().copy_text(text);
                                }
                                if bare_icon_button(
                                    ui,
                                    p,
                                    "trash-filled",
                                    aurora_i18n::tr!("common-clear"),
                                    !visible.is_empty(),
                                    false,
                                    20.0,
                                ) {
                                    pick = Some(ConsolePick::Clear);
                                }
                                let filter_resp = bare_icon_button_resp(
                                    ui,
                                    p,
                                    "filter-filled",
                                    aurora_i18n::tr!("script-console-filter"),
                                    true,
                                    state.filter_open,
                                    20.0,
                                );
                                let was_open = state.filter_open;
                                let open_now = menu::dropdown_placed(
                                    &filter_resp,
                                    p,
                                    egui::PopupCloseBehavior::CloseOnClickOutside,
                                    Some((egui::RectAlign::BOTTOM_END, 4.0)),
                                    |ui| {
                                        ui.set_width(220.0);
                                        let edit = ui.add(
                                            egui::TextEdit::singleline(&mut state.filter)
                                                .frame(egui::Frame::NONE)
                                                .hint_text(aurora_i18n::tr!("script-console-filter"))
                                                .desired_width(208.0),
                                        );
                                        edit.request_focus();
                                    },
                                );
                                if was_open && !open_now {
                                    state.filter.clear();
                                }
                                state.filter_open = open_now;
                                let (scope_icon, scope_tip) = if state.all {
                                    ("globe-filled", aurora_i18n::tr!("script-console-this-object"))
                                } else {
                                    ("cube", aurora_i18n::tr!("script-console-all"))
                                };
                                if bare_icon_button(ui, p, scope_icon, scope_tip, true, !state.all, 20.0) {
                                    state.all = !state.all;
                                }
                            }
                        });
                    });
                    ui.add_space(4.0);
                    // No lines: the panel stays empty, at the
                    // dragged height either way (see above).
                    if state.problems {
                        let mut jump = None;
                        let mut compiler_jump = None;
                        // The same table as Output, with the place in the
                        // time column: a severity bar (red for a compiler
                        // message, amber for a local finding), the muted
                        // location, then the wrapping message. A row click
                        // jumps to it, as an Output row opens its script.
                        enum ProblemJump {
                            Compiler(usize),
                            Live(usize, usize),
                        }
                        let mut rows: Vec<(String, String, egui::Color32, ProblemJump)> = Vec::new();
                        for (index, error) in e.errors.iter().enumerate() {
                            let (place, message) = match editing::error_location(error) {
                                Some((line, column)) => {
                                    let place = aurora_i18n::tr!("script-top-diag-location", line = line as i64, column = column as i64)
                                        .to_string();
                                    let message = error
                                        .trim()
                                        .strip_prefix('(')
                                        .and_then(|rest| rest.split_once(')'))
                                        .map_or_else(|| error.clone(), |(_, rest)| rest.trim().to_owned());
                                    (place, message)
                                }
                                None => (String::new(), error.clone()),
                            };
                            rows.push((place, message, p.danger, ProblemJump::Compiler(index)));
                        }
                        if e.tools.live_diagnostics.matches(
                            if e.tools.processed { &e.tools.processed_source } else { &e.source },
                            e.lua(),
                            e.tools.processed,
                        ) {
                            for diagnostic in &e.tools.live_diagnostics.diagnostics {
                                let place = aurora_i18n::tr!(
                                    "script-top-diag-location",
                                    line = (diagnostic.line + e.first_line()) as i64,
                                    column = (diagnostic.column + e.first_line()) as i64
                                )
                                .to_string();
                                rows.push((
                                    place,
                                    live_problem_message(diagnostic),
                                    p.warn,
                                    ProblemJump::Live(diagnostic.line, diagnostic.column),
                                ));
                            }
                        }
                        crate::ui::scroll_area::ScrollArea::vertical()
                            .id_salt("script_problems")
                            .auto_shrink([false, false])
                            .min_scrolled_height(0.0)
                            .max_height((inner_h - (ui.cursor().top() - inner_top)).max(0.0))
                            .show(ui, |ui| {
                                for (place, message_text, bar, target) in &rows {
                                    let width = ui.available_width();
                                    let place_width = 104.0;
                                    let message_x = 8.0 + place_width + 8.0;
                                    let font = egui::TextStyle::Small.resolve(ui.style());
                                    let message =
                                        ui.painter()
                                            .layout(message_text.clone(), font.clone(), p.ink, (width - message_x).max(1.0));
                                    let row_height = (message.size().y + 4.0).max(18.0);
                                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_height), egui::Sense::click());
                                    resp.widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{place}: {message_text}"))
                                    });
                                    if resp.hovered() {
                                        ui.painter().rect_filled(
                                            rect,
                                            ui.visuals().widgets.inactive.corner_radius,
                                            p.raised.gamma_multiply(0.25),
                                        );
                                    }
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + 2.0, rect.bottom())),
                                        0.0,
                                        *bar,
                                    );
                                    // Every row's content starts past the
                                    // severity bar's gutter, bar or not, so
                                    // the places line up (as Output's times do).
                                    let place_galley = ui.painter().layout_no_wrap(place.clone(), font.clone(), p.muted);
                                    crate::ui::widgets::paint_row_text(
                                        ui.painter(),
                                        place_galley,
                                        rect.left() + 8.0,
                                        rect.top() + 9.0,
                                        p.muted,
                                    );
                                    ui.painter()
                                        .galley(egui::pos2(rect.left() + message_x, rect.top() + 2.0), message, p.ink);
                                    if resp.clicked() {
                                        match target {
                                            ProblemJump::Compiler(index) => compiler_jump = Some(*index),
                                            ProblemJump::Live(line, column) => jump = Some((*line, *column)),
                                        }
                                    }
                                }
                            });
                        if let Some(index) = compiler_jump
                            && let Some(error) = e.errors.get(index)
                            && let Some((line, column)) = editing::error_location(error)
                        {
                            let in_source = e.tools.error_in_source.get(index).copied().unwrap_or(false);
                            e.tools.processed = !in_source && e.tools.diagnostics_processed && !e.tools.processed_source.is_empty();
                            let shown = if e.tools.processed { &e.tools.processed_source } else { &e.source };
                            let at = editing::line_cursor(shown, line.saturating_sub(1), column);
                            editing::select(ui.ctx(), visible_id(id, e.tools.processed), at..at, true);
                            e.tools.scroll_to_cursor = true;
                        }
                        if let Some((line, column)) = jump {
                            let shown = if e.tools.processed { &e.tools.processed_source } else { &e.source };
                            let at = editing::line_cursor(shown, line, column);
                            editing::select(ui.ctx(), visible_id(id, e.tools.processed), at..at, true);
                            e.tools.scroll_to_cursor = true;
                        }
                    } else if !visible.is_empty() {
                        // The scroll area gets exactly the inner
                        // height the header leaves: sized from the
                        // allocated inner height, not from the
                        // available height (which reads past it, to
                        // the window's foot, and would stretch the
                        // frame past the reserved panel height), and
                        // with egui's 64pt minimum scrolled height
                        // lifted, which would do the same.
                        crate::ui::scroll_area::ScrollArea::vertical()
                            .id_salt("script_console")
                            .auto_shrink([false, false])
                            .min_scrolled_height(0.0)
                            .max_height((inner_h - (ui.cursor().top() - inner_top)).max(0.0))
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for entry in &visible {
                                    let width = ui.available_width();
                                    let time_width = 54.0;
                                    let sender_width = if state.all { (width - 140.0).clamp(0.0, 110.0) } else { 0.0 };
                                    let message_x = 8.0 + time_width + if state.all { sender_width + 8.0 } else { 0.0 } + 8.0;
                                    let font = egui::TextStyle::Small.resolve(ui.style());
                                    let ink = if entry.error {
                                        crate::ui::colors::script_error_color()
                                    } else {
                                        p.ink
                                    };
                                    let message = ui
                                        .painter()
                                        .layout(entry.text.clone(), font.clone(), ink, (width - message_x).max(1.0));
                                    let row_height = (message.size().y + 4.0).max(18.0);
                                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_height), egui::Sense::click());
                                    resp.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Button,
                                            true,
                                            format!("{} {}: {}", console_time(entry.time), entry.from, entry.text),
                                        )
                                    });
                                    if resp.hovered() {
                                        ui.painter().rect_filled(
                                            rect,
                                            ui.visuals().widgets.inactive.corner_radius,
                                            p.raised.gamma_multiply(0.25),
                                        );
                                    }
                                    if entry.error {
                                        ui.painter().rect_filled(
                                            egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + 2.0, rect.bottom())),
                                            0.0,
                                            crate::ui::colors::script_error_color(),
                                        );
                                    }
                                    // Every row's content starts past
                                    // the error bar's gutter, bar or
                                    // not, so the times line up.
                                    let time = ui.painter().layout_no_wrap(console_time(entry.time), font.clone(), p.muted);
                                    crate::ui::widgets::paint_row_text(ui.painter(), time, rect.left() + 8.0, rect.top() + 9.0, p.muted);
                                    // In "this object" scope the sender
                                    // column mostly repeats itself, so
                                    // it shows only in "all objects".
                                    if state.all {
                                        let sender = egui::WidgetText::from(RichText::new(entry.from.clone()).color(p.muted)).into_galley(
                                            ui,
                                            Some(egui::TextWrapMode::Truncate),
                                            sender_width,
                                            font,
                                        );
                                        crate::ui::widgets::paint_row_text(
                                            ui.painter(),
                                            sender,
                                            rect.left() + 8.0 + time_width + 8.0,
                                            rect.top() + 9.0,
                                            p.muted,
                                        );
                                    }
                                    ui.painter()
                                        .galley(egui::pos2(rect.left() + message_x, rect.top() + 2.0), message, ink);
                                    if resp.clicked()
                                        && let Some(target) = entry.target
                                    {
                                        pick = Some(ConsolePick::OpenAt(target, entry.line, entry.column, entry.processed));
                                    }
                                }
                            });
                    }
                },
            );
        });
    ui.spacing_mut().item_spacing.y = spacing_y;
    let panel_rect = framed.response.rect;
    let stroke_w = surface_stroke(p).width;
    let cover = egui::Rect::from_min_max(egui::pos2(panel_rect.left(), panel_rect.bottom() - stroke_w), panel_rect.max);
    ui.painter()
        .rect_filled(cover, egui::CornerRadius::ZERO, settings.color(ColorRole::Background, p));
    state.rect = Some(panel_rect);
    pick
}

fn footer(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    settings: &mut ScriptSettings,
    actions: &mut Vec<Action>,
    console_open: &mut bool,
) {
    // Compiler results ride over the source; local findings are listed in
    // the console panel's Problems tab, beside the compiler output.
    status_bar(ui, p, e, id, settings, actions, console_open);
}

fn edit_menu(ui: &mut egui::Ui, p: &Palette, e: &Editor, id: Id, chosen: &mut Option<Command>) {
    super::focus::claim(ui.ctx(), ui.layer_id(), id);
    for (command, icon, label) in [
        (Command::Undo, "arrow-back-up", aurora_i18n::tr!("script-edit-undo")),
        (Command::Redo, "arrow-forward-up", aurora_i18n::tr!("script-edit-redo")),
        (Command::Cut, "cut", aurora_i18n::tr!("script-edit-cut")),
        (Command::Copy, "copy-filled", aurora_i18n::tr!("script-edit-copy")),
        (Command::Paste, "clipboard-text-filled", aurora_i18n::tr!("script-edit-paste")),
        (Command::SelectAll, "select-all", aurora_i18n::tr!("script-edit-select-all")),
        (Command::Deselect, "deselect", aurora_i18n::tr!("script-edit-deselect")),
        (Command::Find, "search-filled", aurora_i18n::tr!("script-search-title")),
        (Command::Goto, "arrow-bar-to-down", aurora_i18n::tr!("script-goto")),
        (Command::GotoDefinition, "crosshair", aurora_i18n::tr!("script-goto-definition")),
        (Command::FoldAll, "caret-right-filled", aurora_i18n::tr!("script-fold-all")),
        (Command::ExpandAll, "caret-down-filled", aurora_i18n::tr!("script-expand-all")),
    ] {
        if menu::item_if(ui, p, icon, label, enabled(command, e, ui.ctx(), id)) {
            *chosen = Some(command);
        }
    }
}

/// The Format menu: the comment and indentation commands moved out of
/// Edit, plus the word wrap switch. Where the Edit menu edits, this one
/// lays the source out.
fn format_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    settings: &mut ScriptSettings,
    chosen: &mut Option<Command>,
    actions: &mut Vec<Action>,
) {
    super::focus::claim(ui.ctx(), ui.layer_id(), id);
    for (command, icon, label) in [
        (Command::Indent, "indent-increase", aurora_i18n::tr!("script-edit-indent")),
        (Command::Outdent, "indent-decrease", aurora_i18n::tr!("script-edit-outdent")),
        (Command::LineComment, "slashes", aurora_i18n::tr!("script-edit-line-comment")),
        (
            Command::BlockComment,
            "code-asterisk",
            aurora_i18n::tr!("script-edit-block-comment"),
        ),
    ] {
        if menu::item_if(ui, p, icon, label, enabled(command, e, ui.ctx(), id)) {
            *chosen = Some(command);
        }
    }
    menu::separator(ui, p);
    if menu::check(
        ui,
        p,
        "arrow-autofit-width",
        aurora_i18n::tr!("script-preferences-word-wrap"),
        settings.word_wrap,
        e.loaded,
    ) {
        settings.word_wrap = !settings.word_wrap;
        actions.push(Action::SettingsChanged);
    }
}

#[allow(clippy::too_many_arguments)]
fn source(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, id: Id, settings: &ScriptSettings, height: f32, search: &Search, tabbed: bool) {
    crate::ui::fonts::install_editor(ui.ctx(), &settings.editor_font_family, settings.tab_width() as f32);
    if std::mem::take(&mut e.tools.reset_history) {
        egui::text_edit::TextEditState::default().store(ui.ctx(), id);
        egui::text_edit::TextEditState::default().store(ui.ctx(), visible_id(id, true));
        e.tools.can_undo = false;
        e.tools.can_redo = false;
        e.tools.history_cursor = None;
    }
    let base_id = id;
    let id = visible_id(id, e.tools.processed);
    // A new floater first lays out an invisible, disabled sizing pass.
    // Keep the request until the source can actually take the keyboard.
    if e.loaded && !ui.is_sizing_pass() && ui.is_enabled() && std::mem::take(&mut e.tools.focus_start) {
        editing::select(ui.ctx(), id, 0..0, true);
        e.tools.scroll_to_cursor = true;
    }
    e.folding
        .sync(if e.tools.processed { &e.tools.processed_source } else { &e.source }, None);
    e.folding.reveal(editing::cursor(ui.ctx(), id).primary);
    // The same sink as the Build Contents list, without an inner inset.
    let mut source_radius = ui.visuals().window_corner_radius;
    if tabbed {
        source_radius.nw = 0;
    }
    let framed = egui::Frame::new()
        .fill(settings.color(ColorRole::Background, p))
        .stroke(surface_stroke(p))
        .corner_radius(source_radius)
        .show(ui, |ui| {
            ui.scope(|ui| {
                ui.visuals_mut().selection.bg_fill = settings.color(ColorRole::Selection, p);
                ui.visuals_mut().text_cursor.stroke.color = settings.color(ColorRole::Cursor, p);
                let font = settings.editor_font(ui.ctx());
                let query = if search.owns(base_id) {
                    search.query.clone()
                } else {
                    String::new()
                };
                let insensitive = search.insensitive;
                let whole_words = search.whole_words;
                let color_editable = e.loaded && e.can_edit && e.saving.is_none() && e.loading.is_none() && !e.tools.processed;
                let editable = color_editable && !e.colors.active();
                // Keep the caret-path row inside the bottom of the
                // source frame, spanning under both the code and the
                // minimap when the text keeps at least 48pt above it.
                let show_path = height >= 48.0 + PATH_ROW_H;
                let editor_height = if show_path { height - PATH_ROW_H } else { height };
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal_top(|ui| {
                    // The map shows whenever it is on, short script
                    // or long: its column is the user's to resize
                    // or switch off, not the layout's to reclaim.
                    let map_width = if settings.minimap && ui.available_width() > 180.0 {
                        f32::from(settings.minimap_width.clamp(40, 100))
                    } else {
                        0.0
                    };
                    let spacing = if map_width > 0.0 { ui.spacing().item_spacing.x } else { 0.0 };
                    let editor_width = (ui.available_width() - map_width - spacing).max(1.0);
                    e.tools.overview_rect = None;
                    let mut galley = None;
                    // No 64pt minimum scrolled height: in a short
                    // window the source gives way under the console
                    // instead of forcing the window taller.
                    let mut scroll = crate::ui::scroll_area::ScrollArea::new([!settings.word_wrap, true]).min_scrolled_height(0.0);
                    if settings.word_wrap {
                        scroll = scroll.horizontal_scroll_offset(0.0);
                    }
                    // The tab brought back: its scroll position comes
                    // with it, from the offset its last drawing kept.
                    if !ui.is_sizing_pass() && std::mem::take(&mut e.tools.restore_scroll) {
                        let kept = if e.tools.processed {
                            e.tools.processed_scroll_offset
                        } else {
                            e.tools.scroll_offset
                        };
                        scroll = scroll.scroll_offset(kept);
                    }
                    let scroll_output = ui
                        .allocate_ui_with_layout(Vec2::new(editor_width, editor_height), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            scroll
                                .id_salt((id, "source"))
                                .auto_shrink([false, false])
                                .max_height(editor_height)
                                .show_viewport(ui, |ui, viewport| {
                                    ui.horizontal_top(|ui| {
                                        let (gutter, _) = ui.allocate_exact_size(Vec2::new(56.0, 1.0), egui::Sense::hover());
                                        let interactive = e.loaded && (e.can_read || !e.source.is_empty());
                                        let lua = e.lua();
                                        let frame_events = ui.ctx().input(|i| i.events.clone());
                                        // The completion list and an active snippet fill take
                                        // their keys before the field sees them, and only
                                        // while they are shown.
                                        let mut accepted_candidate: Option<super::completion::Candidate> = None;
                                        let mut snippet_began = false;
                                        if settings.completion_popup
                                            && editable
                                            && !ui.is_sizing_pass()
                                            && (ui.memory(|m| m.has_focus(id)) || e.tools.prev_focus)
                                        {
                                            let ctx = ui.ctx().clone();
                                            // Ctrl+Space is the source's only while it
                                            // can complete: focused, editable, enabled,
                                            // caret in a completable token. The claim
                                            // is what the app-level reservation reads.
                                            {
                                                let caret = editing::cursor(&ctx, id).primary.index.0;
                                                let source = e.source.clone();
                                                // While the background index is stale the claim
                                                // simply stays as last frame left it.
                                                if e.tools.document_is_fresh(&source, lua) {
                                                    if e.tools.document(&source, lua).typed_word_min(&source, caret, lua, 0, settings.preprocessor).is_some() {
                                                        super::focus::claim_completion(&ctx, id);
                                                    } else {
                                                        super::focus::release_completion(&ctx, id);
                                                    }
                                                }
                                            }
                                            if take_key(&ctx, egui::Modifiers::CTRL, egui::Key::Space)
                                                || take_key(&ctx, egui::Modifiers::MAC_CMD, egui::Key::Space)
                                            {
                                                // Ctrl+Space: the manual request, even with no
                                                // letters typed yet; it also reopens a word
                                                // Escape dismissed.
                                                let caret = editing::cursor(&ctx, id).primary.index.0;
                                                let source = e.source.clone();
                                                let doc = e.tools.document(&source, lua);
                                                if let Some((start, before, _)) = doc.typed_word_min(&source, caret, lua, 0, settings.preprocessor) {
                                                    let items = doc.candidates_min(&source, caret, lua, reference::all(lua), 0, settings.preprocessor, settings.switches);
                                                    e.tools.popup_dismissed = None;
                                                    e.tools.popup = if items.is_empty() {
                                                        None
                                                    } else {
                                                        Some(super::completion::Popup { start, before, items, selected: 0 })
                                                    };
                                                }
                                                ctx.memory_mut(|m| m.request_focus(id));
                                                ctx.request_repaint();
                                            } else if (e.tools.popup.is_some() || e.tools.snippet.is_some())
                                                && take_key(&ctx, egui::Modifiers::NONE, egui::Key::Escape)
                                            {
                                                // One Escape dismisses both sessions.
                                                if let Some(popup) = &e.tools.popup {
                                                    e.tools.popup_dismissed = Some((popup.start, popup.before.clone()));
                                                }
                                                e.tools.popup = None;
                                                e.tools.snippet = None;
                                                ctx.memory_mut(|m| m.request_focus(id));
                                                ctx.request_repaint();
                                            } else {
                                                if let Some(popup) = &mut e.tools.popup {
                                                    if take_key(&ctx, egui::Modifiers::NONE, egui::Key::ArrowUp) {
                                                        popup.move_by(false);
                                                        e.tools.popup_scroll = true;
                                                        ctx.request_repaint();
                                                        ctx.memory_mut(|m| m.request_focus(id));
                                                    } else if take_key(&ctx, egui::Modifiers::NONE, egui::Key::ArrowDown) {
                                                        popup.move_by(true);
                                                        e.tools.popup_scroll = true;
                                                        ctx.request_repaint();
                                                        ctx.memory_mut(|m| m.request_focus(id));
                                                    } else if take_key(&ctx, egui::Modifiers::NONE, egui::Key::Enter)
                                                        || take_key(&ctx, egui::Modifiers::NONE, egui::Key::Tab)
                                                    {
                                                        accepted_candidate = popup.current().cloned();
                                                    }
                                                }
                                                if accepted_candidate.is_none()
                                                    && let Some(session) = &mut e.tools.snippet
                                                {
                                                    if take_key(&ctx, egui::Modifiers::SHIFT, egui::Key::Tab) {
                                                        let range = session.prev();
                                                        editing::select(&ctx, id, range, true);
                                                        ctx.memory_mut(|m| m.request_focus(id));
                                                        ctx.request_repaint();
                                                    } else if take_key(&ctx, egui::Modifiers::NONE, egui::Key::Tab) {
                                                        match session.next() {
                                                            Some(range) => editing::select(&ctx, id, range, true),
                                                            None => {
                                                                let at = session.finish_at();
                                                                e.tools.snippet = None;
                                                                editing::select(&ctx, id, at..at, true);
                                                            }
                                                        }
                                                        ctx.request_repaint();
                                                        ctx.memory_mut(|m| m.request_focus(id));
                                                    }
                                                }
                                            }
                                        }
                                        if let Some(candidate) = &accepted_candidate {
                                            snippet_began = accept_candidate(ui.ctx(), e, id, lua, settings.preprocessor, candidate);
                                        }
                                        if !editable || e.tools.processed || !settings.completion_popup {
                                            e.tools.popup = None;
                                            e.tools.snippet = None;
                                            e.tools.popup_dismissed = None;
                                        }
                                        // While the list or a fill is shown the field captures
                                        // Escape and the vertical arrows, so egui does not
                                        // surrender or move its focus before they are taken.
                                        let capture_keys = e.tools.popup.is_some() || e.tools.snippet.is_some();
                                        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
                                            let layout_t0 = editor_timing_on().then(std::time::Instant::now);
                                            let aids_on = e.loaded && !ui.is_sizing_pass();
                                            let source_text = text.as_str();
                                            let caret = editing::cursor(ui.ctx(), id).primary.index.0;
                                            // The reuse key's moving parts, computed without
                                            // cloning the text: on a hit the whole build
                                            // (lex, job, shaping) is skipped. While the
                                            // pill marks are not fresh-cached the job can
                                            // still change under the same text (adopted
                                            // tags, adjusted marks), so then never hit.
                                            let generation = crate::lsl_keywords::generation();
                                            let scale = ui.ctx().pixels_per_point().to_bits();
                                            let installed_at = crate::ui::fonts::installed_at(ui.ctx()).unwrap_or(0).max(crate::ui::fonts::editor_generation_frame(ui.ctx()));
                                            let pills_applicable = settings.param_pills && e.loaded && !e.tools.processed;
                                            let pill_fresh = pills_applicable
                                                && e.tools.pill_cache.is_fresh(source_text, lua, &font, generation, scale, Some(installed_at));
                                            let mut pill_fp: u64 = 0;
                                            if pill_fresh {
                                                for tag in e.tools.pill_cache.cached(source_text, lua, &font) {
                                                    pill_fp = (pill_fp
                                                        ^ (tag.at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                                                        ^ u64::from(tag.room.to_bits()))
                                                    .wrapping_mul(0x100_0000_01B3);
                                                }
                                            }
                                            let caret_line = if aids_on && settings.highlight_current_line {
                                                use egui::TextBuffer as _;
                                                let byte = source_text.byte_index_from_char_index(egui::text::CharIndex(caret)).0;
                                                source_text[..byte].bytes().filter(|b| *b == b'\n').count()
                                            } else {
                                                0
                                            };
                                            let mut palette_fp: u64 = 0xCBF2_9CE4_8482_2325;
                                            for role in ColorRole::ALL {
                                                let c = settings.color(role, p).to_array();
                                                palette_fp = (palette_fp ^ u64::from_le_bytes([c[0], c[1], c[2], c[3], 0, 0, 0, 0]))
                                                    .wrapping_mul(0x100_0000_01B3);
                                            }
                                            let amber = p.amber.gamma_multiply(0.3).to_array();
                                            palette_fp = (palette_fp ^ u64::from_le_bytes([amber[0], amber[1], amber[2], amber[3], 0, 0, 0, 0]))
                                                .wrapping_mul(0x100_0000_01B3);
                                            let mut flags: u64 = 0;
                                            for (bit, on) in [
                                                (1_u64, settings.word_wrap),
                                                (2, settings.param_pills),
                                                (4, settings.highlight_current_line),
                                                (8, settings.highlight_bracket),
                                                (16, aids_on),
                                                (32, e.loaded),
                                                (64, e.tools.processed),
                                                (128, lua),
                                                (256, pill_fresh),
                                            ] {
                                                if on {
                                                    flags |= bit;
                                                }
                                            }
                                            let eff_wrap = if settings.word_wrap { wrap } else { f32::INFINITY };
                                            let collapsed_fp = e.folding.layout_stamp();
                                            let hit = e.tools.galley_cache.as_ref().filter(|(k, _)| {
                                                k.text == source_text
                                                    && k.wrap_bits == eff_wrap.to_bits()
                                                    && k.font == font
                                                    && k.tab_width == settings.tab_width()
                                                    && k.query == query
                                                    && k.insensitive == insensitive
                                                    && k.whole_words == whole_words
                                                    && k.flags == flags
                                                    && k.caret_line == caret_line
                                                    && k.collapsed_fp == collapsed_fp
                                                    && k.palette_fp == palette_fp
                                                    && k.scale_bits == scale
                                                    && k.keywords_gen == generation
                                                    && k.fonts_at == installed_at
                                                    && k.pill_fp == pill_fp
                                                    && (!pills_applicable || pill_fresh)
                                            }).map(|(_, galley)| galley.clone());
                                            if let Some(galley) = hit {
                                                // The bracket overlay is caret-driven, not
                                                // baked into the galley: recompute it alone.
                                                let bracket = if aids_on && settings.highlight_bracket {
                                                    let (tokens, fresh) = document_bg_cached(
                                                        &mut e.tools.doc_cache,
                                                        &mut e.tools.doc_gen,
                                                        &mut e.tools.hover_decl,
                                                        &mut e.tools.lex_cache,
                                                        &mut e.tools.index,
                                                        source_text,
                                                        lua,
                                                    );
                                                    if fresh {
                                                        editing::bracket_match_tokens(source_text, caret, &tokens.tokens).or_else(|| {
                                                            lua.then(|| editing::lua_block_match_tokens(source_text, caret, &tokens.tokens)).flatten()
                                                        })
                                                    } else {
                                                        None
                                                    }
                                                } else {
                                                    None
                                                };
                                                e.tools.bracket_now = bracket;
                                                if let Some(t0) = layout_t0 {
                                                    e.tools.timing.layout += t0.elapsed();
                                                    e.tools.timing.layout_calls += 1;
                                                }
                                                return galley;
                                            }
                                            let key = GalleyKey {
                                                text: source_text.to_owned(),
                                                wrap_bits: eff_wrap.to_bits(),
                                                font: font.clone(),
                                                tab_width: settings.tab_width(),
                                                query: query.clone(),
                                                insensitive,
                                                whole_words,
                                                flags,
                                                caret_line,
                                                collapsed_fp,
                                                palette_fp,
                                                scale_bits: scale,
                                                keywords_gen: generation,
                                                fonts_at: installed_at,
                                                pill_fp,
                                            };
                                            let mut build_job = |source_text: &str| {
                                                // One lexing of this text for every
                                                // subsystem below (cached across the
                                                // layouter calls of a frame).
                                                let lex_t0 = editor_timing_on().then(std::time::Instant::now);
                                                let shared = shared_tokens(&mut e.tools.lex_cache, source_text, lua);
                                                if let Some(t0) = lex_t0 {
                                                    e.tools.timing.lex += t0.elapsed();
                                                }
                                                let job_t0 = editor_timing_on().then(std::time::Instant::now);
                                                let custom_t0 = editor_timing_on().then(std::time::Instant::now);
                                                e.tools.index.poll(&mut e.tools.doc_cache, &mut e.tools.doc_gen, &mut e.tools.hover_decl);
                                                let mut job = e.highlighter.custom_tokens(
                                                    source_text,
                                                    p,
                                                    font.clone(),
                                                    settings,
                                                    &query,
                                                    insensitive,
                                                    whole_words,
                                                    lua,
                                                    &shared,
                                                );
                                                if let Some(t0) = custom_t0 {
                                                    e.tools.timing.custom += t0.elapsed();
                                                }
                                                // panel_script_ed.xml enables wrapping; only the visual rows change.
                                                job.wrap.max_width = if settings.word_wrap { wrap } else { f32::INFINITY };
                                                let pills_t0 = editor_timing_on().then(std::time::Instant::now);
                                                if settings.param_pills && e.loaded && !e.tools.processed {
                                                    let small = super::arg_pills::pill_font(&font);
                                                    let marks: Vec<(usize, f32)> = {
                                                        let mut measure = |name: &str| {
                                                            ui.fonts_mut(|fonts| {
                                                                fonts
                                                                    .layout_no_wrap(
                                                                        name.to_owned(),
                                                                        small.clone(),
                                                                        egui::Color32::PLACEHOLDER,
                                                                    )
                                                                    .size()
                                                                    .x
                                                            })
                                                        };
                                                        let ctx = ui.ctx();
                                                        let generation = crate::lsl_keywords::generation();
                                                        let scale = ctx.pixels_per_point().to_bits();
                                                        let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
                                                        let installed_at =
                                                            Some(crate::ui::fonts::installed_at(ctx).unwrap_or(0).max(crate::ui::fonts::editor_generation_frame(ctx)));
                                                        // Background tags that landed for this text: measure and adopt.
                                                        if let Some((src, tags)) = e.tools.index.tags.take()
                                                            && src == source_text
                                                        {
                                                            e.tools.pill_cache.adopt(tags, source_text, lua, &font, generation, scale, frame, &mut measure);
                                                        }
                                                        if e.tools.pill_cache.is_fresh(source_text, lua, &font, generation, scale, installed_at) {
                                                            e.tools.pill_cache.cached(source_text, lua, &font).iter().map(|tag| (tag.at, tag.room)).collect()
                                                        } else if source_text.len() <= 64 * 1024 {
                                                            // Small text: scan now (sub-millisecond), as the
                                                            // completion document does above its own threshold.
                                                            e.tools
                                                                .pill_cache
                                                                .resolve_shared(source_text, lua, &font, generation, scale, frame, installed_at, &mut measure, Some(&shared))
                                                                .iter()
                                                                .map(|tag| (tag.at, tag.room))
                                                                .collect()
                                                        } else {
                                                            // Queue the scan on the worker.
                                                            e.tools.index.request(source_text, lua, shared.clone());
                                                            // The previous text's tags, shifted by the edit:
                                                            // no pill-room blink while the rescan flies.
                                                            e.tools.pill_cache.adjusted(source_text).iter().map(|tag| (tag.at, tag.room)).collect()
                                                        }
                                                    };
                                                    super::arg_pills::reserve_room(&mut job, &marks);
                                                }
                                                if let Some(t0) = pills_t0 {
                                                    e.tools.timing.pills += t0.elapsed();
                                                }
                                                let folding_t0 = editor_timing_on().then(std::time::Instant::now);
                                                e.folding.sync(source_text, if lua { None } else { Some(&shared) });
                                                e.folding.layout(&mut job);
                                                if let Some(t0) = folding_t0 {
                                                    e.tools.timing.folding += t0.elapsed();
                                                }
                                                let tabstops_t0 = editor_timing_on().then(std::time::Instant::now);
                                                split_tab_stops(&mut job, source_text, settings.tab_width(), &mut e.tools.tab_stops);
                                                if let Some(t0) = tabstops_t0 {
                                                    e.tools.timing.tabstops += t0.elapsed();
                                                }
                                                let bracket_t0 = editor_timing_on().then(std::time::Instant::now);
                                                let bracket = if aids_on && settings.highlight_bracket {
                                                    let caret = editing::cursor(ui.ctx(), id).primary.index.0;
                                                    let (tokens, fresh) = document_bg_cached(
                                                        &mut e.tools.doc_cache,
                                                        &mut e.tools.doc_gen,
                                                        &mut e.tools.hover_decl,
                                                        &mut e.tools.lex_cache,
                                                        &mut e.tools.index,
                                                        source_text,
                                                        lua,
                                                    );
                                                    let tokens = &tokens.tokens;
                                                    // A stale index's ranges do not belong to this text:
                                                    // no bracket highlight until the worker lands.
                                                    if fresh {
                                                        editing::bracket_match_tokens(source_text, caret, tokens).or_else(|| {
                                                            lua.then(|| editing::lua_block_match_tokens(source_text, caret, tokens)).flatten()
                                                        })
                                                    } else {
                                                        None
                                                    }
                                                } else {
                                                    None
                                                };
                                                if let Some(t0) = bracket_t0 {
                                                    e.tools.timing.bracket += t0.elapsed();
                                                }
                                                if let Some(t0) = job_t0 {
                                                    e.tools.timing.job += t0.elapsed();
                                                }
                                                (job, bracket)
                                            };
                                            let source_text = text.as_str();
                                            let caret = editing::cursor(ui.ctx(), id).primary.index.0;
                                            let (mut job, bracket) = build_job(source_text);
                                            if aids_on {
                                                // Bracket marks and (when wrapped) the current
                                                // line paint as overlays in `paint_aids`: baking
                                                // them into the job cost a second full layout
                                                // whenever they needed adjusting to wrapped rows.
                                                let mut no_line;
                                                let job_settings = if settings.word_wrap {
                                                    no_line = settings.clone();
                                                    no_line.highlight_current_line = false;
                                                    &no_line
                                                } else {
                                                    settings
                                                };
                                                let bg_t0 = editor_timing_on().then(std::time::Instant::now);
                                                paint_job_backgrounds(&mut job, source_text, caret, lua, job_settings, p, None, None);
                                                if let Some(t0) = bg_t0 {
                                                    e.tools.timing.job += t0.elapsed();
                                                }
                                            }
                                            let fonts_t0 = editor_timing_on().then(std::time::Instant::now);
                                            let galley = ui.fonts_mut(|f| f.layout_job(job));
                                            if let Some(t0) = fonts_t0 {
                                                e.tools.timing.fonts += t0.elapsed();
                                            }
                                            // Sizing-pass galleys (aids off) are throwaway
                                            // measurements: storing one would evict the
                                            // real pass's entry and thrash the cache while
                                            // a window is being moved or resized.
                                            if aids_on {
                                                e.tools.galley_cache = Some((key, galley.clone()));
                                            }
                                            e.tools.bracket_now = bracket;
                                            if let Some(t0) = layout_t0 {
                                                e.tools.timing.layout += t0.elapsed();
                                                e.tools.timing.layout_calls += 1;
                                            }
                                            galley
                                        };
                                        let mut show = |ui: &mut egui::Ui, buffer: &mut dyn egui::TextBuffer| {
                                            egui::TextEdit::multiline(buffer)
                                                .id(id)
                                                .code_editor()
                                                .event_filter(egui::EventFilter {
                                                    tab: true,
                                                    horizontal_arrows: false,
                                                    vertical_arrows: capture_keys,
                                                    escape: capture_keys,
                                                })
                                                .layouter(&mut layouter)
                                                .desired_width(f32::INFINITY)
                                                .desired_rows(1)
                                                .min_size(Vec2::new(0.0, (viewport.height() - 8.0).max(0.0)))
                                                .frame(egui::Frame::new().inner_margin(4.0))
                                                .interactive(interactive)
                                                .show(ui)
                                        };
                                        // A secondary press inside the selection keeps it
                                        // (for the context menu's Cut/Copy): egui collapses
                                        // the selection to the click point on any press,
                                        // so remember it and put it back after the show
                                        // when the press landed inside it.
                                        let pre_selection = editing::cursor(ui.ctx(), id);
                                        let secondary_press = ui.input(|i| {
                                            i.events.iter().find_map(|event| match event {
                                                egui::Event::PointerButton {
                                                    pos,
                                                    button: egui::PointerButton::Secondary,
                                                    pressed: true,
                                                    ..
                                                } => Some(*pos),
                                                _ => None,
                                            })
                                        });
                                        let output = if editable {
                                            indent::edit(ui, id, &mut e.source, settings.tab_width(), show)
                                        } else {
                                            let mut text = if e.tools.processed {
                                                e.tools.processed_source.as_str()
                                            } else {
                                                e.source.as_str()
                                            };
                                            show(ui, &mut text)
                                        };
                                        galley = Some(output.galley.clone());
                                        if let Some(pos) = secondary_press
                                            && !pre_selection.is_empty()
                                        {
                                            let clicked = output.galley.cursor_from_pos(pos - output.galley_pos);
                                            let lo = pre_selection.primary.index.0.min(pre_selection.secondary.index.0);
                                            let hi = pre_selection.primary.index.0.max(pre_selection.secondary.index.0);
                                            if (lo..=hi).contains(&clicked.index.0) {
                                                editing::select(ui.ctx(), id, lo..hi, true);
                                            }
                                        }
                                        let mut chosen = None;
                                        menu::context_menu(&output.response, p, |ui| edit_menu(ui, p, e, base_id, &mut chosen));
                                        if let Some(command) = chosen {
                                            // Context commands use the same dispatcher as the menus.
                                            ui.ctx().data_mut(|d| d.insert_temp(Id::unique((base_id, "command")), command));
                                        }
                                        // A text edit this frame drives the snippet ranges
                                        // and (re)opens the list for the word being typed.
                                        let source_changed = e.source != e.tools.prev_source;
                                        let began = snippet_began || accepted_candidate.is_some();
                                        let post_t0 = editor_timing_on().then(std::time::Instant::now);
                                        if editable && !ui.is_sizing_pass() {
                                            let caret_now = output.cursor_range.map(|range| range.primary.index.0);
                                            if settings.completion_popup {
                                                if source_changed && !began {
                                                    // Undo/redo can remove the expansion
                                                    // itself: the fill is over, not adjusted.
                                                    let undone = frame_events.iter().any(|event| {
                                                        matches!(event, egui::Event::Key { key: egui::Key::Z | egui::Key::Y, pressed: true, modifiers, .. } if modifiers.ctrl || modifiers.command)
                                                    });
                                                    if undone {
                                                        e.tools.snippet = None;
                                                    } else if let Some(session) = &mut e.tools.snippet {
                                                        let prev_len = e.tools.prev_source.chars().count();
                                                        let new_len = e.source.chars().count();
                                                        if let Some(caret) = caret_now {
                                                            let delta = new_len as isize - prev_len as isize;
                                                            let (edit, added) = if !e.tools.prev_selection.is_empty() {
                                                                let edit = e.tools.prev_selection.clone();
                                                                let added = (edit.end as isize - edit.start as isize + delta).max(0) as usize;
                                                                (edit, added)
                                                            } else if delta > 0 {
                                                                // a pure insertion at the caret:
                                                                // an empty edit there, `delta` added
                                                                let at = caret.saturating_sub(delta as usize);
                                                                (at..at, delta as usize)
                                                            } else if delta < 0 {
                                                                (caret..caret + delta.unsigned_abs(), 0)
                                                            } else {
                                                                let edit = caret.saturating_sub(1)..caret;
                                                                let added = (edit.end as isize - edit.start as isize).max(0) as usize;
                                                                (edit, added)
                                                            };
                                                            session.adjust(edit, added);
                                                        }
                                                    }
                                                }
                                                        if source_changed && !began {
                                                    if !super::completion::edit_opens_completion(&frame_events, lua) {
                                                        // paste, undo and other commands
                                                        // change the source without opening
                                                        e.tools.popup = None;
                                                    } else {
                                                        let source_text = e.source.clone();
                                                        // While the background index is stale (a typing
                                                        // burst), keep the popup as it is this frame
                                                        // instead of rebuilding the index here. The
                                                        // worker gets a bounded moment to land first:
                                                        // it has had the frame since the layouter
                                                        // queued it.
                                                        e.tools.index.poll_wait(
                                                            &mut e.tools.doc_cache,
                                                            &mut e.tools.doc_gen,
                                                            &mut e.tools.hover_decl,
                                                            std::time::Duration::from_millis(2),
                                                        );
                                                        let fresh = e.tools.document_is_fresh(&source_text, lua);
                                                        let typed = if fresh {
                                                            caret_now.and_then(|caret| {
                                                                e.tools.document_bg(&source_text, lua).typed_word_min(&source_text, caret, lua, 0, settings.preprocessor)
                                                            })
                                                        } else {
                                                            None
                                                        };
                                                        // a dismissal lasts for its token only
                                                        if e.tools.popup_dismissed.as_ref().is_some_and(|(dstart, dbefore)| {
                                                            typed.as_ref().is_none_or(|(start, before, _)| start != dstart || before != dbefore)
                                                        }) {
                                                            e.tools.popup_dismissed = None;
                                                        }
                                                        let collapsed = output.cursor_range.is_some_and(|range| range.is_empty());
                                                        if !collapsed {
                                                            e.tools.popup = None;
                                                        }
                                                        match typed {
                                                            Some((start, before, _))
                                                                if collapsed && e.tools.popup_dismissed != Some((start, before.clone())) =>
                                                            {
                                                                let same = e
                                                                    .tools
                                                                    .popup
                                                                    .as_ref()
                                                                    .is_some_and(|popup| popup.start == start && popup.before == before);
                                                                if !same {
                                                                    // typing opens from two letters; a list
                                                                    // already open (Ctrl+Space) follows the
                                                                    // word below that too
                                                                    if e.tools.popup.is_none() && before.chars().count() < 2 {
                                                                        e.tools.popup = None;
                                                                    } else {
                                                                        let caret = caret_now.expect("typed");
                                                                        let items = e
                                                                            .tools
                                                                            .document_bg(&source_text, lua)
                                                                            .candidates_min(&source_text, caret, lua, reference::all(lua), 0, settings.preprocessor, settings.switches);
                                                                        e.tools.popup = if items.is_empty() {
                                                                            None
                                                                        } else {
                                                                            Some(super::completion::Popup {
                                                                                start,
                                                                                before,
                                                                                items,
                                                                                selected: 0,
                                                                            })
                                                                        };
                                                                    }
                                                                }
                                                            }
                                                            Some(_) => {}
                                                            None => {
                                                                if fresh {
                                                                    e.tools.popup = None;
                                                                }
                                                            }
                                                        }
                                                    }
                                        } else if !source_changed && e.tools.popup.is_some() {
                                                    let token = e.tools.popup.as_ref().map(|popup| (popup.start, popup.before.clone()));
                                                    let source_text = e.source.clone();
                                                    e.tools.index.poll_wait(
                                                        &mut e.tools.doc_cache,
                                                        &mut e.tools.doc_gen,
                                                        &mut e.tools.hover_decl,
                                                        std::time::Duration::from_millis(2),
                                                    );
                                                    let fresh = e.tools.document_is_fresh(&source_text, lua);
                                                    let typed = if fresh {
                                                        caret_now.and_then(|caret| e.tools.document_bg(&source_text, lua).typed_word_min(&source_text, caret, lua, 0, settings.preprocessor))
                                                    } else {
                                                        None
                                                    };
                                                    let same = !fresh
                                                        || typed.as_ref().is_some_and(|(start, before, _)| {
                                                            token.as_ref().is_some_and(|(pstart, pbefore)| start == pstart && before == pbefore)
                                                        });
                                                    if !same {
                                                        e.tools.popup = None;
                                                    }
                                                }
                                            } else {
                                                e.tools.popup = None;
                                            }
                                        }
                                        if let Some(t0) = post_t0 {
                                            e.tools.timing.post += t0.elapsed();
                                            if source_changed {
                                                e.tools.timing.edits += 1;
                                            }
                                        }
                                        let paint_t0 = editor_timing_on().then(std::time::Instant::now);
                                        if e.loaded && !ui.is_sizing_pass() {
                                            paint_aids(
                                                ui,
                                                p,
                                                settings,
                                                &output,
                                                if e.tools.processed { &e.tools.processed_source } else { &e.source },
                                                &font,
                                                e.tools.bracket_now.as_ref(),
                                            );
                                            let shown = if e.tools.processed { &e.tools.processed_source } else { &e.source };
                                            let live = e.tools.live_diagnostics.matches(shown, lua, e.tools.processed);
                                            if !e.errors.is_empty() || (live && !e.tools.live_diagnostics.diagnostics.is_empty()) {
                                                let painter = ui.painter().with_clip_rect(output.text_clip_rect);
                                                let starts = problem_line_starts(shown);
                                                let mut painted = std::collections::HashSet::new();
                                                for (index, error) in e.errors.iter().enumerate() {
                                                    let in_source = e.tools.error_in_source.get(index).copied().unwrap_or(false);
                                                    let processed = !in_source && e.tools.diagnostics_processed && !e.tools.processed_source.is_empty();
                                                    if processed != e.tools.processed { continue; }
                                                    if let Some((line, _)) = editing::error_location(error) {
                                                        paint_problem_line(&painter, &output, shown, &starts, line.saturating_sub(1), p.danger, &mut painted);
                                                    }
                                                }
                                                if live {
                                                    for diagnostic in &e.tools.live_diagnostics.diagnostics {
                                                        paint_problem_line(&painter, &output, shown, &starts, diagnostic.line, p.warn, &mut painted);
                                                    }
                                                }
                                            }
                                        }
                                        let mut popup_clicked: Option<super::completion::Candidate> = None;
                                        if settings.completion_popup && editable && !ui.is_sizing_pass() {
                                            popup_clicked = completion_popup(ui, p, &mut e.tools, id, settings, &output, lua);
                                        }
                                        // Taken now, applied once `text` is no longer borrowed.
                                        let selection_failed = ui
                                            .ctx()
                                            .data_mut(|d| d.remove_temp::<bool>(id.with("selection_error")))
                                            .unwrap_or(false);
                                        let text = if e.tools.processed { &e.tools.processed_source } else { &e.source };
                                        e.colors.draw(ui, p, text, &output, &e.highlighter.colors, color_editable);
                                        if settings.param_pills && e.loaded && !e.tools.processed && !ui.is_sizing_pass() {
                                            let fresh_tags = e.tools.pill_cache.cached(text, lua, &font);
                                            let adjusted;
                                            let tags = if fresh_tags.is_empty() {
                                                adjusted = e.tools.pill_cache.adjusted(text);
                                                &adjusted
                                            } else {
                                                fresh_tags
                                            };
                                            super::arg_pills::paint_tags(ui, p, text, &output, tags, &e.highlighter.colors, &font, &mut e.tools.pill_glyphs);
                                        }
                                        // The script highlighter already paints every result a subtle amber.
                                        // Make only the active Find result prominent, even while the Find
                                        // floater owns the keyboard focus. Match notecard search styling.
                                        if search.owns(base_id)
                                            && !ui.memory(|m| m.has_focus(id))
                                            && let Some(matches) = e.highlighter.matches_for(text, &query, insensitive, whole_words)
                                            && let Some(range) = search.active_range_from_matches(ui.ctx(), id, matches)
                                        {
                                            let mut shapes = Vec::new();
                                            for rect in crate::ui::chat::range_rects(&output.galley, output.galley_pos, range) {
                                                if !rect.intersects(output.text_clip_rect) {
                                                    continue;
                                                }
                                                let rect = rect.intersect(output.text_clip_rect);
                                                shapes.push(egui::Shape::rect_stroke(
                                                    rect,
                                                    ui.visuals().widgets.inactive.corner_radius,
                                                    egui::Stroke::new(1.5, p.amber),
                                                    egui::StrokeKind::Outside,
                                                ));
                                            }
                                            ui.painter().with_clip_rect(output.text_clip_rect).add(egui::Shape::Vec(shapes));
                                        }
                                        if editable
                                            && (output.response.changed()
                                                || e.tools.history_cursor != output.cursor_range
                                                || ui
                                                    .ctx()
                                                    .data_mut(|d| d.remove_temp::<bool>(Id::unique((id, "history_dirty"))))
                                                    .unwrap_or(false))
                                        {
                                            let range = output.cursor_range.unwrap_or_default();
                                            let current = (range, e.source.clone());
                                            let undo = output.state.undoer();
                                            e.tools.can_undo = undo.has_undo(&current);
                                            e.tools.can_redo = undo.has_redo(&current);
                                            e.tools.history_cursor = output.cursor_range;
                                        }
                                        if let Some(range) = output.cursor_range {
                                            e.tools.position = editing::position(text, range.primary.index.0);
                                        }
                                        // Ctrl+click jumps to the declaration when the
                                        // clicked word is one of the script's own names.
                                        if ui.input(|i| {
                                            i.events.iter().any(|e| {
                                                matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, modifiers, .. } if modifiers.ctrl)
                                            })
                                        })
                                            && let Some(pos) = output.response.hover_pos()
                                        {
                                            let at = output.galley.cursor_from_pos(pos - output.galley_pos).index.0;

                                            if let Some(decl) = super::completion::declaration_at(text, at, lua, reference::all(lua)) {
                                                editing::select(ui.ctx(), id, decl.range.start..decl.range.start, true);
                                                e.tools.scroll_to_cursor = true;
                                            }
                                        }
                                        if std::mem::take(&mut e.tools.scroll_to_cursor) {
                                            let rect = output
                                                .galley
                                                .pos_from_cursor(editing::cursor(ui.ctx(), id).primary)
                                                .translate(output.galley_pos.to_vec2());
                                            ui.scroll_to_rect(rect, Some(egui::Align::Center));
                                        }
                                        let changed_now = if settings.change_bars && e.loaded && !e.tools.processed {
                                            // Diffing both whole texts per frame: reuse
                                            // the region while neither text moved.
                                            let fresh = e
                                                .tools
                                                .changed_cache
                                                .as_ref()
                                                .is_some_and(|(base, shown, _)| base == &e.baseline && shown == &e.source);
                                            if !fresh {
                                                let region = super::completion::changed_region(&e.baseline, &e.source);
                                                e.tools.changed_cache = Some((e.baseline.clone(), e.source.clone(), region));
                                            }
                                            e.tools.changed_cache.as_ref().expect("just stored").2.clone()
                                        } else {
                                            None
                                        };
                                        e.tools.changed_now = changed_now.clone();
                                        let left = gutter.left() + viewport.min.x;
                                        let visible = ui.clip_rect().intersect(egui::Rect::everything_right_of(left + 56.0));
                                        let content = egui::Rect::from_min_size(output.galley_pos, output.galley.size());
                                        crate::ui::widgets::drag_autoscroll(ui, &output.response, visible, content, !settings.word_wrap);
                                        let clip = egui::Rect::from_min_max(
                                            egui::pos2(left, ui.clip_rect().top()),
                                            egui::pos2(left + 56.0, ui.clip_rect().bottom()),
                                        );
                                        let painter = ui.painter().with_clip_rect(clip);
                                        // The gutter keeps the face's left corners, square
                                        // where it meets the code.
                                        let radius = ui.visuals().window_corner_radius;
                                        painter.rect_filled(
                                            clip,
                                            egui::CornerRadius {
                                                nw: if tabbed { 0 } else { radius.nw },
                                                sw: radius.sw,
                                                ..Default::default()
                                            },
                                            settings.color(ColorRole::Background, p),
                                        );
                                        let mut line = e.first_line();
                                        let mut line_start = true;
                                        for row in &output.galley.rows {
                                            let y = output.galley_pos.y + row.pos.y;
                                            if y > clip.bottom() {
                                                break;
                                            }
                                            if line_start && row.height() >= 1.0 && y + row.height() >= clip.top() {
                                                painter.text(
                                                    egui::pos2(left + 50.0, y),
                                                    egui::Align2::RIGHT_TOP,
                                                    line.to_string(),
                                                    font.clone(),
                                                    if line == e.tools.position.0 + e.first_line() {
                                                        settings.color(ColorRole::Cursor, p)
                                                    } else {
                                                        p.muted
                                                    },
                                                );
                                                if changed_now.as_ref().is_some_and(|region| region.contains(&(line - e.first_line())))
                                                    && row.height() > 2.0
                                                {
                                                    painter.rect_filled(
                                                        egui::Rect::from_min_max(
                                                            egui::pos2(left + 52.0, y + 1.0),
                                                            egui::pos2(left + 55.0, y + row.height() - 1.0),
                                                        ),
                                                        0.0,
                                                        p.amber,
                                                    );
                                                }
                                            }
                                            if row.ends_with_newline {
                                                line += 1;
                                            }
                                            line_start = row.ends_with_newline;
                                        }
                                        painter.line_segment(
                                            [egui::pos2(left + 55.0, clip.top()), egui::pos2(left + 55.0, clip.bottom())],
                                            surface_stroke(p),
                                        );
                                        if e.folding.reveal(output.cursor_range.unwrap_or_default().primary) {
                                            ui.ctx().request_repaint();
                                        }
                                        e.folding.draw(ui, p, id, &output, left);
                                        // it: the editor must not steal the menu's hover.
                                        if !e.tools.insertion_open {
                                            // Demo screenshots rest the pointer mid-word
                                            // whatever the layout: remember where the
                                            // hovered word is painted (see
                                            // demo_insertion_events).
                                            if std::env::var("AURORA_DEMO_SCRIPTS").is_ok_and(|m| m == "hover-docs")
                                                && let Some(byte) = text.find("llSay")
                                            {
                                                let chars = text[..byte].chars().count() + 2;
                                                e.tools.demo_hover_rect = Some(
                                                    output
                                                        .galley
                                                        .pos_from_cursor(egui::text::CCursor::new(chars))
                                                        .translate(output.galley_pos.to_vec2()),
                                                );
                                            }
                                            if let Some(pos) = output.response.hover_pos() {
                                                let at = output.galley.cursor_from_pos(pos - output.galley_pos).index.0;
                                                let (hover_name, signature, tooltip) =
                                                    if let Some(entry) = reference::get(editing::word(text, at, lua), lua) {
                                                        (Some(entry.name.clone()), entry.signature.clone(), entry.tooltip.clone())
                                                    } else if let Some(decl) = declaration_cached(e, &text.to_owned(), at, lua) {
                                                        (Some(decl.name.clone()), decl.signature.clone(), String::new())
                                                    } else {
                                                        (None, String::new(), String::new())
                                                    };
                                                if hover_settled(&mut e.tools.docs_hover, ui.ctx(), hover_name.as_deref())
                                                    && hover_name.is_some()
                                                {
                                                    // The docs follow the cursor, like the
                                                    // Insert menu's popover.
                                                    let screen = ui.ctx().content_rect();
                                                    let right = pos.x + 6.0 + 300.0 <= screen.right();
                                                    show_docs(
                                                        ui.ctx(),
                                                        p,
                                                        id.with("hover_docs"),
                                                        pos,
                                                        if right { egui::Align::LEFT } else { egui::Align::RIGHT },
                                                        highlight_signature(
                                                            &mut e.tools.docs_highlight,
                                                            ui.ctx(),
                                                            p,
                                                            settings,
                                                            &signature,
                                                            lua,
                                                        ),
                                                        &tooltip,
                                                    );
                                                }
                                            } else {
                                                hover_settled(&mut e.tools.docs_hover, ui.ctx(), None);
                                            }
                                        }
                                        if let Some(candidate) = &popup_clicked {
                                            accept_candidate(ui.ctx(), e, id, lua, settings.preprocessor, candidate);
                                        }
                                        if selection_failed {
                                            e.fail(aurora_i18n::tr!("script-selection-edit-failed"));
                                        }
                                        e.tools.prev_focus = output.response.has_focus();
                                        if e.tools.prev_source != e.source {
                                            e.tools.prev_source.clone_from(&e.source);
                                        }
                                        if let Some(range) = output.cursor_range {
                                            let [first, last] = range.sorted_cursors();
                                            e.tools.prev_selection = first.index.0..last.index.0;
                                            e.tools.prev_caret = range.primary.index.0;
                                        }
                                        if let Some(t0) = paint_t0 {
                                            e.tools.timing.paint += t0.elapsed();
                                            e.tools.timing.frames += 1;
                                            if e.tools.timing.frames >= 60 {
                                                let t = std::mem::take(&mut e.tools.timing);
                                                let per = |d: std::time::Duration| d.as_secs_f64() * 1000.0 / f64::from(t.frames);
                                                log::info!(
                                                    "editor timing at frame {}: {} frames, {} layouts, {} edits: layout {:.3} ms, post-edit {:.3} ms, paint {:.3} ms per frame (lex {:.3} ms, job {:.3} ms, fonts {:.3} ms; custom {:.3}, crumb {:.3}, pills {:.3}, folding {:.3}, tabstops {:.3}, bracket {:.3})",
                                                    ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT),
                                                    t.frames,
                                                    t.layout_calls,
                                                    t.edits,
                                                    per(t.layout),
                                                    per(t.post),
                                                    per(t.paint),
                                                    per(t.lex),
                                                    per(t.job),
                                                    per(t.fonts),
                                                    per(t.custom),
                                                    per(t.crumb),
                                                    per(t.pills),
                                                    per(t.folding),
                                                    per(t.tabstops),
                                                    per(t.bracket)
                                                );
                                            }
                                        }
                                    });
                                })
                        })
                        .inner;
                    if map_width > 0.0
                        && let Some(galley) = galley
                    {
                        let minimap_t0 = editor_timing_on().then(std::time::Instant::now);
                        minimap(ui, p, e, id, settings, &galley, &scroll_output, map_width, editor_height, !show_path);
                        if let Some(t0) = minimap_t0 {
                            e.tools.timing.paint += t0.elapsed();
                        }
                    }
                    let drawn_offset = scroll_output.state.unclamped_offset();
                    if id != base_id {
                        e.tools.processed_scroll_offset = drawn_offset;
                    } else {
                        e.tools.scroll_offset = drawn_offset;
                    }
                    #[cfg(test)]
                    {
                        e.tools.scroll_id = Some(scroll_output.id);
                    }
                });
                if show_path {
                    path_row(ui, p, e, base_id, settings);
                } else {
                    e.tools.path_rect = None;
                }
            });
        });
    e.tools.source_rect = Some(framed.response.rect);
}

/// Accept a candidate through the editor's own undo-aware replace: the
/// whole typed word goes, the caret lands after the insertion, and one
/// undo takes it back. Returns true when a snippet fill began.
fn accept_candidate(
    ctx: &egui::Context,
    e: &mut Editor,
    id: Id,
    lua: bool,
    preprocessor: bool,
    candidate: &super::completion::Candidate,
) -> bool {
    let caret = editing::cursor(ctx, id).primary.index.0;
    let source = e.source.clone();
    // the same token rules that opened the list, minimum 0 included:
    // a Ctrl+Space list accepts at zero or one typed letters too
    let Some((start, before, whole)) = e.tools.document(&source, lua).typed_word_min(&source, caret, lua, 0, preprocessor) else {
        e.tools.popup = None;
        return false;
    };
    if let Some(popup) = &e.tools.popup
        && (popup.start != start || popup.before != before)
    {
        e.tools.popup = None;
        return false;
    }
    if candidate.kind == super::completion::Kind::Snippet {
        let mut indent = String::new();
        let mut at_line_start = true;
        for c in e.source.chars().take(start) {
            if c == '\n' {
                indent.clear();
                at_line_start = true;
            } else if at_line_start {
                if c == ' ' || c == '\t' {
                    indent.push(c);
                } else {
                    at_line_start = false;
                }
            }
        }
        let Some(text) = super::completion::expand(&candidate.name, lua, &indent) else {
            return false;
        };
        if !editing::replace(ctx, id, &mut e.source, whole.clone(), &text.body) {
            e.tools.popup = None;
            return false;
        }
        let (session, first) = super::completion::SnippetSession::begin(&text, whole.start);
        editing::select(ctx, id, first, true);
        e.tools.snippet = Some(session);
        e.tools.popup = None;
        e.tools.popup_dismissed = Some((whole.start, candidate.name.clone()));
        ctx.memory_mut(|m| m.request_focus(id));
        return true;
    }
    let next = e.source.chars().nth(whole.end);
    let inserted = super::completion::accepted_text(candidate, next);
    if !editing::replace(ctx, id, &mut e.source, whole.clone(), &inserted) {
        e.tools.popup = None;
        return false;
    }
    if let Some(session) = &mut e.tools.snippet {
        session.adjust(whole.clone(), inserted.chars().count());
    }
    e.tools.popup = None;
    e.tools.popup_dismissed = Some((whole.start, candidate.name.clone()));
    ctx.memory_mut(|m| m.request_focus(id));
    false
}

/// Back the current line, the word's other occurrences and a bracket
/// pair with section backgrounds, which egui paints behind the glyphs.
/// Strengths rise with priority: line, occurrences, brackets. The
/// segments come from one sweep over the aids' boundaries, so a repeated
/// word costs a sort, not a scan per section or piece; a section that
/// already carries a background (a search mark) keeps it.
fn paint_job_backgrounds(
    job: &mut egui::text::LayoutJob,
    source: &str,
    caret: usize,
    lua: bool,
    settings: &ScriptSettings,
    p: &Palette,
    bracket: Option<&[std::ops::Range<usize>; 2]>,
    line_range: Option<&std::ops::Range<usize>>,
) {
    use egui::TextBuffer as _;
    let to_bytes = |range: &std::ops::Range<usize>| {
        source.byte_index_from_char_index(egui::text::CharIndex(range.start)).0
            ..source.byte_index_from_char_index(egui::text::CharIndex(range.end)).0
    };
    // by priority: 1 current line, 2 occurrences, 3 brackets
    let colors = [
        p.raised.gamma_multiply(0.38),
        p.raised.gamma_multiply(0.13),
        p.raised.gamma_multiply(0.30),
        p.raised.gamma_multiply(0.55),
    ];
    let mut aids: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    if settings.highlight_current_line {
        let range = line_range.cloned().unwrap_or_else(|| {
            let caret_byte = source.byte_index_from_char_index(egui::text::CharIndex(caret)).0.min(source.len());
            let start = source[..caret_byte].rfind('\n').map_or(0, |i| i + 1);
            let stop = source[caret_byte..].find('\n').map_or(source.len(), |i| caret_byte + i);
            start..stop
        });
        if range.end > range.start {
            aids.push((range, 1));
        }
    }
    if settings.highlight_word {
        for range in editing::word_occurrences(source, caret, lua, |name| super::syntax::catalog(lua).word(name).is_some()) {
            aids.push((to_bytes(&range), 2));
        }
    }
    if let Some(pair) = bracket {
        for range in pair {
            aids.push((to_bytes(range), 3));
        }
    }
    if aids.is_empty() {
        return;
    }
    // One sweep: at each boundary the active counts give the winning
    // priority for the stretch to the next boundary.
    let mut events: Vec<(usize, isize, usize)> = Vec::with_capacity(aids.len() * 2);
    for (range, priority) in &aids {
        events.push((range.start, 1, *priority));
        events.push((range.end, -1, *priority));
    }
    events.sort_unstable();
    let mut segments: Vec<(std::ops::Range<usize>, egui::Color32)> = Vec::new();
    let mut counts = [0isize; 4];
    let mut at = 0usize;
    let mut index = 0usize;
    while index < events.len() {
        let boundary = events[index].0;
        if boundary > at
            && let Some(priority) = (1..=3).rev().find(|priority| counts[*priority] > 0)
        {
            let segment = at..boundary;
            match segments.last_mut() {
                Some((last, color)) if last.end == at && *color == colors[priority] => {
                    last.end = boundary;
                }
                _ => segments.push((segment, colors[priority])),
            }
        }
        while index < events.len() && events[index].0 == boundary {
            counts[events[index].2] += events[index].1;
            index += 1;
        }
        at = boundary;
    }
    if segments.is_empty() {
        return;
    }
    let mut sections = Vec::with_capacity(job.sections.len());
    let mut segment_at = 0usize;
    for section in job.sections.drain(..) {
        let start = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        let mut piece_at = start;
        while piece_at < end {
            while segment_at < segments.len() && segments[segment_at].0.end <= piece_at {
                segment_at += 1;
            }
            let covering = segments
                .get(segment_at)
                .filter(|(range, _)| range.start <= piece_at && piece_at < range.end);
            let limit = match segments.get(segment_at) {
                Some((range, _)) if range.start > piece_at => end.min(range.start),
                _ => covering.map_or(end, |(range, _)| end.min(range.end)),
            };
            let mut format = section.format.clone();
            if let Some((_, color)) = covering
                && format.background == egui::Color32::TRANSPARENT
            {
                format.background = *color;
            }
            sections.push(egui::text::LayoutSection {
                leading_space: if piece_at == start { section.leading_space } else { 0.0 },
                byte_range: piece_at.into()..limit.into(),
                format,
            });
            piece_at = limit;
        }
    }
    job.sections = sections;
}

/// The caret's visual row as a byte range, when its logical line wraps
/// over more than one row; `None` when the line is a single row.
#[cfg(test)]
fn caret_row_range(galley: &egui::Galley, source: &str, caret: usize) -> Option<std::ops::Range<usize>> {
    use egui::TextBuffer as _;
    let rect = galley.pos_from_cursor(egui::text::CCursor::new(caret));
    let row_at = galley.rows.iter().position(|row| (row.pos.y - rect.min.y).abs() < 0.5)?;
    let mut first = row_at;
    while first > 0 && !galley.rows[first - 1].ends_with_newline {
        first -= 1;
    }
    let mut last = row_at;
    while last + 1 < galley.rows.len() && !galley.rows[last].ends_with_newline {
        last += 1;
    }
    if last == first {
        return None;
    }
    let mut char_at = 0usize;
    let (mut start_char, mut end_char) = (0usize, 0usize);
    for (index, row) in galley.rows.iter().enumerate() {
        if index == row_at {
            start_char = char_at;
        }
        char_at += row.glyphs.len();
        if row.ends_with_newline {
            char_at += 1;
        }
        if index == row_at {
            end_char = char_at - usize::from(row.ends_with_newline);
        }
    }
    let byte = |ch: usize| source.byte_index_from_char_index(egui::text::CharIndex(ch)).0;
    Some(byte(start_char)..byte(end_char))
}

/// Give each literal tab its own section in the font variant whose tab
/// advance is that tab's next stop, so the laid-out source uses the
/// same next-stop columns as the minimap, guides and preview, at any
/// tab size. Source bytes and caret indices are untouched.
fn split_tab_stops(
    job: &mut egui::text::LayoutJob,
    source: &str,
    tab: usize,
    cache: &mut Option<(String, usize, std::collections::HashMap<usize, usize>)>,
) {
    let tab = tab.clamp(1, 8);
    if !cache.as_ref().is_some_and(|(text, t, _)| *t == tab && text == source) {
        let mut stops: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        if source.contains('\t') {
            let mut column = 0usize;
            for (byte, ch) in source.char_indices() {
                match ch {
                    '\n' => column = 0,
                    '\t' => {
                        let width = indent::next_stop(column, tab);
                        stops.insert(byte, width);
                        column += width;
                    }
                    _ => column += 1,
                }
            }
        }
        *cache = Some((source.to_owned(), tab, stops));
    }
    let stops = &cache.as_ref().expect("just stored").2;
    if stops.is_empty() {
        return;
    }
    let mut cuts: Vec<usize> = Vec::with_capacity(stops.len() * 2);
    for byte in stops.keys() {
        cuts.push(*byte);
        cuts.push(byte + 1);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut sections = Vec::new();
    let mut cut_at = 0usize;
    for section in job.sections.drain(..) {
        let start = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        // sections and cuts are both in byte order: one pass over the cuts
        while cut_at < cuts.len() && cuts[cut_at] <= start {
            cut_at += 1;
        }
        let mut points: Vec<usize> = Vec::new();
        let mut scan = cut_at;
        while scan < cuts.len() && cuts[scan] < end {
            points.push(cuts[scan]);
            scan += 1;
        }
        points.push(end);
        let mut at = start;
        for point in points {
            let mut format = section.format.clone();
            if let Some(width) = stops.get(&at)
                && point == at + 1
            {
                format.font_id.family = crate::ui::fonts::editor_tab_family(*width);
            }
            sections.push(egui::text::LayoutSection {
                leading_space: if at == start { section.leading_space } else { 0.0 },
                byte_range: at.into()..point.into(),
                format,
            });
            at = point;
        }
    }
    job.sections = sections;
}

/// The reading aids painted over the text: the indent guides, the
/// current line (its empty remainder past the last glyph, and — with
/// word wrap, where the job backs only unwrapped lines — the caret's
/// whole visual row), and the bracket pair's marks, each only when
/// it stands on one visual row. Unwrapped, the text itself is backed
/// by `paint_job_backgrounds`, behind the glyphs.
fn paint_aids(
    ui: &mut egui::Ui,
    p: &Palette,
    settings: &ScriptSettings,
    output: &egui::text_edit::TextEditOutput,
    text: &str,
    font: &egui::FontId,
    bracket: Option<&[std::ops::Range<usize>; 2]>,
) {
    let Some(range) = output.cursor_range else { return };
    let clip = output.text_clip_rect;
    let painter = ui.painter().with_clip_rect(clip);
    if settings.highlight_current_line {
        let rect = output.galley.pos_from_cursor(range.primary);
        if rect.height() >= 1.0 {
            let y = output.galley_pos.y + rect.min.y;
            // Wrapped: the caret's visual row only, painted over. The
            // job-backed logical line would also wash the wrapped
            // continuation rows the caret is not on.
            let band = if settings.word_wrap {
                egui::Rect::from_min_max(egui::pos2(clip.left(), y), egui::pos2(clip.right(), y + rect.height())).intersect(clip)
            } else {
                let row_end = output
                    .galley
                    .rows
                    .iter()
                    .find(|row| (row.pos.y - rect.min.y).abs() < 0.5)
                    .map_or(clip.left(), |row| output.galley_pos.x + row.rect().max.x);
                egui::Rect::from_min_max(egui::pos2(row_end.max(clip.left()), y), egui::pos2(clip.right(), y + rect.height()))
                    .intersect(clip)
            };
            if band.width() > 0.0 && band.height() >= 1.0 {
                painter.rect_filled(band, 0.0, p.raised.gamma_multiply(0.13));
            }
        }
    }
    // The bracket pair's marks, over the glyphs: a mark split over
    // wrapped rows is skipped, as it was in the job backgrounds.
    if let Some(pair) = bracket {
        for range in pair {
            let rects = crate::ui::chat::range_rects(&output.galley, output.galley_pos, range.clone());
            if rects.len() == 1 {
                painter.rect_filled(rects[0].intersect(clip), 0.0, p.raised.gamma_multiply(0.55));
            }
        }
    }
    if settings.indent_guides {
        let space = ui
            .painter()
            .layout_no_wrap(" ".to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x;
        if space > 0.0 {
            let tab = settings.tab_width();
            // Lazy: only the lines above the clip bottom are walked,
            // however long the script is.
            let mut lines = text.split('\n');
            let mut current = lines.next();
            let mut first = true;
            for row in &output.galley.rows {
                let y = output.galley_pos.y + row.pos.y;
                if y > clip.bottom() {
                    break;
                }
                if first
                    && y + row.height() >= clip.top()
                    && let Some(line_text) = current
                {
                    for level in 1..=super::completion::indent_levels(line_text, tab) {
                        let x = output.galley_pos.x + level as f32 * tab as f32 * space;
                        if x >= clip.right() {
                            break;
                        }
                        if x >= clip.left() {
                            painter.line_segment(
                                [egui::pos2(x, y), egui::pos2(x, y + row.height())],
                                egui::Stroke::new(1.0, p.muted_dim.gamma_multiply(0.55)),
                            );
                        }
                    }
                }
                if row.ends_with_newline {
                    current = lines.next();
                }
                first = row.ends_with_newline;
            }
        }
    }
}

/// The completion list under the caret: scrolling rows over a fixed
/// signature-and-help band. Returns the clicked row, if any.
fn completion_popup(
    ui: &mut egui::Ui,
    p: &Palette,
    tools: &mut Tools,
    id: Id,
    settings: &ScriptSettings,
    output: &egui::text_edit::TextEditOutput,
    lua: bool,
) -> Option<super::completion::Candidate> {
    let popup = tools.popup.as_ref()?;
    let range = output.cursor_range?;
    let caret_rect = output.galley.pos_from_cursor(range.primary).translate(output.galley_pos.to_vec2());
    let ctx = ui.ctx().clone();
    let screen = ctx.content_rect();
    const WIDTH: f32 = 340.0;
    const ROWS: f32 = 180.0;
    let band_h = popup.current().map_or(0.0, super::completion::band_height);
    let wanted = ROWS + band_h + 28.0;
    let gap = 2.0;
    let below = caret_rect.bottom() + gap + wanted <= screen.bottom();
    let (pivot_h, anchor_x) = if caret_rect.left() + WIDTH <= screen.right() {
        (egui::Align::LEFT, caret_rect.left())
    } else {
        (egui::Align::RIGHT, caret_rect.right())
    };
    let pivot = match (pivot_h, below) {
        (egui::Align::LEFT, true) => egui::Align2::LEFT_TOP,
        (egui::Align::LEFT, false) => egui::Align2::LEFT_BOTTOM,
        (_, true) => egui::Align2::RIGHT_TOP,
        (_, false) => egui::Align2::RIGHT_BOTTOM,
    };
    let anchor = egui::pos2(anchor_x, if below { caret_rect.bottom() + gap } else { caret_rect.top() - gap });
    let pointer_moved = ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
    let scroll_selected = tools.popup_scroll;
    let mut clicked = None;
    let mut hovered = None;
    let area_known = ctx.memory(|m| m.area_rect(id.with("completion_popup"))).is_some();
    egui::Area::new(id.with("completion_popup"))
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(anchor)
        .show(&ctx, |ui| {
            overlay(ui, p, egui::Margin::symmetric(8, 6), |ui| {
                ui.set_min_width(WIDTH);
                ui.set_max_width(WIDTH);
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt((id, "completion_rows"))
                    .max_height(ROWS)
                    .show(ui, |ui| {
                        let mut selected_rect = None;
                        for (index, candidate) in popup.items.iter().enumerate() {
                            let detail = if candidate.declared && !candidate.is_function {
                                candidate.signature.as_str()
                            } else {
                                ""
                            };
                            let row = menu::suggestion_row(ui, p, candidate.kind.icon(), &candidate.name, detail, index == popup.selected);
                            if row.hovered() {
                                hovered = Some(index);
                            }
                            if row.clicked() {
                                clicked = Some(index);
                            }
                            if index == popup.selected {
                                selected_rect = Some(row.rect);
                            }
                        }
                        if scroll_selected && let Some(rect) = selected_rect {
                            ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        }
                    });
                if band_h > 0.0 {
                    crate::ui::widgets::divider(ui, p);
                }
                ui.allocate_ui_with_layout(Vec2::new(WIDTH, band_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(WIDTH);
                    if let Some(candidate) = popup.current() {
                        if !candidate.signature.is_empty() {
                            // the hover popover's own highlighted signature
                            let job = highlight_signature(&mut tools.docs_highlight, ui.ctx(), p, settings, &candidate.signature, lua);
                            ui.add(egui::Label::new(job).truncate());
                        }
                        let preview = super::completion::help_preview(&candidate.help);
                        if !preview.is_empty() {
                            ui.label(RichText::new(preview).small().color(p.muted));
                        }
                    }
                });
            });
        });
    // A new area's shapes join the output next frame; ask for another
    // pass so the list shows in the frame it opens.
    if !area_known {
        ctx.request_discard("show the completion list on its first frame");
    }
    if pointer_moved
        && let Some(index) = hovered
        && let Some(popup) = tools.popup.as_mut()
    {
        popup.selected = index;
    }
    tools.popup_scroll = false;
    clicked.and_then(|index| tools.popup.as_ref().and_then(|popup| popup.items.get(index)).cloned())
}

fn minimap<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    settings: &ScriptSettings,
    galley: &egui::Galley,
    scroll: &egui::scroll_area::ScrollAreaOutput<R>,
    width: f32,
    height: f32,
    round_bottom: bool,
) {
    let text = if e.tools.processed { &e.tools.processed_source } else { &e.source };
    let lua = e.lua();
    let generation = crate::lsl_keywords::generation();
    if e.tools.minimap_cache.as_ref().is_none_or(|(source, language, known, tab, _)| {
        source != text || *language != lua || *known != generation || *tab != settings.tab_width()
    }) {
        let shared = shared_tokens(&mut e.tools.lex_cache, text, lua);
        e.tools.minimap_cache = Some((
            text.clone(),
            lua,
            generation,
            settings.tab_width(),
            super::syntax::overview_lines_tokens(&shared, text, settings.tab_width()),
        ));
    }
    let Some((_, _, _, _, lines)) = &e.tools.minimap_cache else {
        return;
    };
    let (allocated, response) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click_and_drag());
    e.tools.overview_rect = Some(allocated);
    let rect = allocated;
    let painter = ui.painter().with_clip_rect(rect);
    // A faint panel instead of a separator line, square where it meets
    // the code and rounded at the frame's right edge, like the gutter.
    let radius = ui.visuals().window_corner_radius;
    painter.rect_filled(
        rect,
        egui::CornerRadius {
            ne: radius.ne,
            se: if round_bottom { radius.se } else { 0 },
            ..Default::default()
        },
        settings.color(ColorRole::Background, p).lerp_to_gamma(p.raised, 0.18),
    );
    // Keep the panel flush with its frame while insetting its contents.
    let rect = rect.shrink(4.0);
    let painter = painter.with_clip_rect(rect);
    // Every row fits the map, however long the script: one scale for the
    // bars, the diagnostics, the viewport highlight and click navigation.
    // Rows, not logical lines, so a wrapped line resolves by its display
    // rows in both the highlight and the click target.
    let step = (rect.height() / galley.rows.len().max(1) as f32).min(3.0);
    let opacity = f32::from(settings.minimap_opacity.clamp(10, 100)) / 100.0;
    let mut row_line: Vec<usize> = Vec::with_capacity(galley.rows.len());
    let mut line = 0usize;
    let mut first = None;
    let mut last = 0;
    let top = scroll.state.clamped_offset().y;
    let bottom = top + scroll.inner_rect.height();
    for (row_index, row) in galley.rows.iter().enumerate() {
        row_line.push(line);
        if row.pos.y + row.height() >= top && row.pos.y <= bottom {
            first.get_or_insert(row_index);
            last = row_index;
        }
        if row.ends_with_newline {
            line += 1;
        }
    }
    if let Some(first) = first
        && last.saturating_sub(first) + 1 < galley.rows.len()
    {
        let highlight = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() + first as f32 * step),
            egui::pos2(rect.right(), rect.top() + (last + 1) as f32 * step),
        );
        // the selection violet still reads on the tinted strip ground
        painter.rect_filled(
            highlight,
            ui.visuals().window_corner_radius,
            settings.color(ColorRole::Selection, p).gamma_multiply(0.45 * opacity),
        );
    }
    let errors: std::collections::HashSet<_> = e
        .errors
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            let in_source = e.tools.error_in_source.get(*index).copied().unwrap_or(false);
            let processed = !in_source && e.tools.diagnostics_processed && !e.tools.processed_source.is_empty();
            processed == e.tools.processed
        })
        .filter_map(|(_, error)| editing::error_location(error))
        .map(|(line, _)| line.saturating_sub(1))
        .collect();
    let bar_width = (rect.width() - 4.0).max(0.0);
    let edge = rect.left() + bar_width;
    // One shape per display row: when rows outnumber points (step < 1)
    // a pixel row's bars merge into a single rect — the widest span, the
    // first bar's colour, any diagnostic on its lines — so painting stays
    // bounded by the map's height however long the script is. Click and
    // drag still resolve through `step` below.
    let mut rows: Vec<(f32, Option<(f32, f32, egui::Color32)>, bool, bool)> = Vec::new();
    for (index, &line_index) in row_line.iter().enumerate() {
        let y = rect.top() + index as f32 * step;
        if y >= rect.bottom() {
            break;
        }
        let bucket = if step < 1.0 { (index as f32 * step).floor() } else { index as f32 };
        let mut span = None;
        if settings.minimap
            && let Some((Some((start, end)), role)) = lines.get(line_index)
        {
            let x = rect.left() + *start as f32 * bar_width / 80.0;
            let right = (rect.left() + *end as f32 * bar_width / 80.0).min(edge);
            // A bar starting at or past the edge (deep indent) keeps a
            // minimum visible width at the edge instead of vanishing.
            let (x, right) = if x < right { (x, right) } else { (edge - 2.0, edge) };
            span = Some((x, right, settings.color(*role, p).gamma_multiply(0.46 * opacity)));
        }
        let error = errors.contains(&line_index);
        let changed_tick = e.tools.changed_now.as_ref().is_some_and(|region| region.contains(&line_index));
        if let Some(last) = rows.last_mut()
            && last.0 == bucket
        {
            if let Some((x, right, _)) = span {
                match &mut last.1 {
                    Some((min_x, max_right, _)) => {
                        *min_x = min_x.min(x);
                        *max_right = max_right.max(right);
                    }
                    none @ None => *none = span,
                }
            }
            last.2 |= error;
            last.3 |= changed_tick;
        } else {
            rows.push((bucket, span, error, changed_tick));
        }
    }
    for (bucket, span, error, changed_tick) in rows {
        let (top, height) = if step < 1.0 {
            (rect.top() + bucket, 1.0)
        } else {
            (rect.top() + bucket * step, step)
        };
        if let Some((x, right, color)) = span {
            painter.rect_filled(
                egui::Rect::from_min_max(egui::pos2(x, top), egui::pos2(right, top + height)),
                0.0,
                color,
            );
        }
        if changed_tick {
            painter.rect_filled(
                egui::Rect::from_min_max(egui::pos2(rect.right() - 3.0, top), egui::pos2(rect.right(), top + height.max(2.0))),
                0.0,
                p.amber,
            );
        }
        if error {
            painter.rect_filled(
                egui::Rect::from_min_max(egui::pos2(rect.right() - 3.0, top), egui::pos2(rect.right(), top + height.max(2.0))),
                0.0,
                p.danger.gamma_multiply(opacity),
            );
        }
    }
    if (response.clicked() || response.dragged())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let offset = (pos.y - rect.top()).max(0.0);
        let direct = (offset / step) as usize;
        // With step < 1 several rows share a pixel row: keep the clicked
        // row inside the bucket the pointer is in, instead of the raw
        // projection (which can land on a row painted above the click).
        let row_index = if step < 1.0 {
            let bucket = offset.floor();
            let mut first = (bucket / step).ceil() as usize;
            while first > 0 && ((first - 1) as f32 * step).floor() >= bucket {
                first -= 1;
            }
            while (first as f32 * step).floor() < bucket {
                first += 1;
            }
            let mut last = first;
            while last + 1 < galley.rows.len() && ((last + 1) as f32 * step).floor() == bucket {
                last += 1;
            }
            let hi = last.min(galley.rows.len().saturating_sub(1));
            if first > hi { hi } else { direct.clamp(first, hi) }
        } else {
            direct
        }
        .min(galley.rows.len().saturating_sub(1));
        // The clicked row's own text position, so wrapped rows after the
        // first are reachable. The char offset comes from the row index
        // itself (preceding rows including their newlines), not through
        // the row's y coordinate: folded rows share one y and would
        // resolve to the first of them. Affinity matches what
        // `cursor_from_pos` returns at a row's start, so the caret and
        // the scroll target stay on the clicked row.
        if let Some(row) = galley.rows.get(row_index) {
            let mut at = egui::text::CharIndex::ZERO;
            for preceding in &galley.rows[..row_index] {
                at += preceding.char_count_including_newline();
            }
            let mut cursor = egui::text::CCursor::new(at.0);
            cursor.prefer_next_row = row.char_count_excluding_newline().0 > 0;
            editing::select_cursor(ui.ctx(), id, cursor, true);
            e.tools.scroll_to_cursor = true;
            ui.ctx().request_repaint();
        }
    }
}

/// True once `name` has been hovered continuously for the popover delay.
/// Call every frame with the current hover target (or `None` when nothing
/// is hovered); while waiting it asks for another frame so the popover
/// still appears without further input.
fn hover_settled(pending: &mut Option<(String, std::time::Instant)>, ctx: &egui::Context, name: Option<&str>) -> bool {
    const DELAY: std::time::Duration = std::time::Duration::from_millis(500);
    let Some(name) = name else {
        *pending = None;
        return false;
    };
    match pending {
        Some((current, at)) if current.as_str() == name => {
            if at.elapsed() >= DELAY {
                true
            } else {
                ctx.request_repaint();
                false
            }
        }
        slot => {
            *slot = Some((name.to_owned(), std::time::Instant::now()));
            ctx.request_repaint();
            false
        }
    }
}

/// A function signature laid out in the editor's syntax colours.
fn highlight_signature(
    highlight: &mut super::syntax::Highlighter,
    ctx: &egui::Context,
    p: &Palette,
    settings: &ScriptSettings,
    signature: &str,
    lua: bool,
) -> egui::text::LayoutJob {
    highlight.custom(signature, p, settings.editor_font(ctx), settings, "", false, false, lua)
}

/// Function documentation popover for the Insert menu and editor hover:
/// the signature above its description. The panel hangs its `align_h`
/// edge on the anchor and flips vertically to stay on screen, following
/// the cursor that owns the anchor.
fn show_docs(
    ctx: &egui::Context,
    p: &Palette,
    area: egui::Id,
    anchor: egui::Pos2,
    align_h: egui::Align,
    mut signature: egui::text::LayoutJob,
    tooltip: &str,
) {
    signature.wrap.max_width = 300.0;
    let screen = ctx.content_rect();
    let wanted = ctx.memory(|m| m.area_rect(area)).map_or(220.0, |rect| rect.height());
    let wide = 300.0;
    let gap = 6.0;
    let anchor = egui::pos2(
        anchor.x.clamp(screen.left() + 4.0, screen.right() - 4.0),
        anchor.y.clamp(screen.top() + 4.0, screen.bottom() - 4.0),
    );
    let below = anchor.y + gap + wanted <= screen.bottom();
    let pivot = if align_h == egui::Align::LEFT {
        if below { egui::Align2::LEFT_TOP } else { egui::Align2::LEFT_BOTTOM }
    } else if below {
        egui::Align2::RIGHT_TOP
    } else {
        egui::Align2::RIGHT_BOTTOM
    };
    egui::Area::new(area)
        // Display only: the panel must never take the hover from the
        // pointer (source text or Insert row) that keeps it open.
        .interactable(false)
        .fade_in(false)
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            overlay(ui, p, egui::Margin::symmetric(10, 8), |ui| {
                ui.set_min_width(wide);
                ui.set_max_width(wide);
                ui.label(signature);
                if !tooltip.is_empty() {
                    crate::ui::widgets::divider(ui, p);
                    ui.label(RichText::new(tooltip).color(p.muted));
                }
            });
        });
}

fn insertion(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, id: Id, settings: &ScriptSettings) {
    let lua = e.lua();
    let mut chosen = None;
    ui.add_enabled_ui(
        e.loaded && e.can_edit && e.saving.is_none() && !e.tools.processed && !e.colors.active(),
        |ui| {
            // CloseOnClickOutside, like the old combo box: clicking into
            // the filter field places the caret instead of closing the
            // menu; picking a row still closes it explicitly below.
            let mut insert_config = egui::containers::menu::MenuConfig::default();
            insert_config.close_behavior = egui::PopupCloseBehavior::CloseOnClickOutside;
            let (button_response, popup_inner) = egui::containers::menu::MenuButton::new(aurora_i18n::tr!("script-menu-insert"))
                .config(insert_config)
                .ui(ui, |ui| {
                    super::focus::claim(ui.ctx(), ui.layer_id(), id);
                    let field = crate::ui::widgets::search_text_edit(ui, p, &mut e.tools.insert_filter, |edit| {
                        edit.id(id.with("insert_filter"))
                            .desired_width(260.0)
                            .hint_text(aurora_i18n::tr!("script-insert-filter"))
                    });
                    if !e.tools.insertion_open {
                        field.request_focus();
                    }
                    crate::ui::widgets::divider(ui, p);
                    // Only the results scroll, keeping the search field visible.
                    let mut results = crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt((id, "insert_results"))
                        .max_height(220.0);
                    if field.changed() {
                        results = results.vertical_scroll_offset(0.0);
                    }
                    let filter = e.tools.insert_filter.trim().to_lowercase();
                    let mut hovered: Option<(&str, &str, egui::Rect)> = None;
                    let mut hovering = false;
                    results.show(ui, |ui| {
                        let mut found = false;
                        for entry in reference::all(lua)
                            .iter()
                            .filter(|e| e.group == "functions" && e.name.to_lowercase().contains(&filter))
                        {
                            let first = !found;
                            found = true;
                            let row = ui.selectable_label(false, &entry.name);
                            if first {
                                e.tools.insert_first_row = Some(row.rect);
                            }
                            if row.hovered() {
                                hovering = true;
                                if hover_settled(&mut e.tools.insert_hover, ui.ctx(), Some(entry.name.as_str())) {
                                    hovered = Some((entry.signature.as_str(), entry.tooltip.as_str(), row.rect));
                                }
                            }
                            if row.clicked() {
                                chosen = Some(entry.name.clone());
                                ui.close();
                            }
                        }
                        if !found {
                            ui.label(RichText::new(aurora_i18n::tr!("script-insert-empty")).color(p.muted));
                        }
                    });
                    if !hovering {
                        hover_settled(&mut e.tools.insert_hover, ui.ctx(), None);
                    }
                    // Each hovered function shows its docs beside the menu, like
                    // a submenu: the default tooltip opens far from the cursor.
                    if let Some((signature, tooltip, row)) = hovered {
                        // The docs hang off the menu's outer edge, aligned with
                        // the row, like a submenu.
                        let menu = ui.min_rect();
                        let screen = ui.ctx().content_rect();
                        let right = menu.right() + 6.0 + 300.0 <= screen.right();
                        let anchor = egui::pos2(if right { menu.right() + 6.0 } else { menu.left() - 6.0 }, row.top());
                        show_docs(
                            ui.ctx(),
                            p,
                            id.with("insert_docs"),
                            anchor,
                            if right { egui::Align::LEFT } else { egui::Align::RIGHT },
                            highlight_signature(&mut e.tools.docs_highlight, ui.ctx(), p, settings, signature, lua),
                            tooltip,
                        );
                    }
                });
            e.tools.insertion_open = popup_inner.is_some();
            // Demo screenshots: open the menu directly. The automated
            // pointer cannot reliably land a click through the loading
            // overlay and the window's opening frames. Forcing the popup
            // open is the same support other menus use for their demos.
            if e.loaded
                && std::env::var("AURORA_DEMO_SCRIPTS")
                    .is_ok_and(|m| matches!(m.as_str(), "insert-filter" | "insert-empty" | "insert-docs"))
            {
                egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&button_response));
            }
        },
    );
    if let Some(name) = chosen {
        let [a, b] = editing::cursor(ui.ctx(), id).sorted_cursors();
        if editing::replace(ui.ctx(), id, &mut e.source, a.index.0..b.index.0, &name) {
            ui.ctx().memory_mut(|m| m.request_focus(id));
            e.tools.scroll_to_cursor = true;
            e.tools.help.visit(&name);
        } else {
            e.fail(aurora_i18n::tr!("script-source-too-large"));
        }
    }
}

pub(super) fn dialogs(
    ctx: &egui::Context,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    settings: &mut ScriptSettings,
    prefs: &mut Panels,
    actions: &mut Vec<Action>,
) {
    poll_files(ctx, e, id, settings, actions);
    if let Some(command) = ctx.data_mut(|d| d.remove_temp::<Command>(Id::unique((id, "command")))) {
        run(command, e, ctx, id, settings, prefs, actions);
    }
    let original_id = id;
    let id = visible_id(id, e.tools.processed);
    e.tools.help.lua = e.lua();
    if e.tools.help.show(
        ctx,
        p,
        id,
        if e.tools.processed { &e.tools.processed_source } else { &e.source },
        settings,
    ) {
        actions.push(Action::SettingsChanged);
    }
    e.tools.shortcuts.show(ctx, p, id);
    if e.tools.goto {
        let mut open = true;
        Floater::new(
            &format!("{id:?}_goto"),
            aurora_i18n::tr!("script-goto"),
            ctx.content_rect().center(),
            Vec2::new(285.0, 115.0),
        )
        .fixed()
        .show(ctx, p, &mut open, |ui| {
            ui.horizontal(|ui| {
                ui.label(if e.lua() {
                    aurora_i18n::tr!("script-goto-line-lua")
                } else {
                    aurora_i18n::tr!("script-goto-line")
                });
                let input = ui.add(crate::ui::widgets::restricted_number(
                    egui::DragValue::new(&mut e.tools.goto_line).range(0..=usize::MAX),
                    crate::ui::widgets::TextPolicy::Digits,
                ));
                if flat_button(ui, p, aurora_i18n::tr!("script-goto-go")).clicked()
                    || (input.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)))
                {
                    let text = if e.tools.processed { &e.tools.processed_source } else { &e.source };
                    let at = editing::line_cursor(text, e.tools.goto_line.saturating_sub(e.first_line()), 0);
                    editing::select(ctx, id, at..at, true);
                    e.tools.goto = false;
                    e.tools.scroll_to_cursor = true;
                }
            });
        });
        e.tools.goto &= open;
    }
    if e.tools.library {
        let lua = e.lua();
        Floater::new(
            &format!("{id:?}_library"),
            aurora_i18n::tr!("script-help-library"),
            ctx.content_rect().center() - Vec2::new(280.0, 240.0),
            Vec2::new(560.0, 480.0),
        )
        .show(ctx, p, &mut e.tools.library, |ui| {
            crate::ui::widgets::search_text_edit(ui, p, &mut e.tools.insert_filter, |edit| edit);
            let filter = e.tools.insert_filter.to_lowercase();
            let mut keyword = None;
            crate::ui::scroll_area::ScrollArea::vertical().show(ui, |ui| {
                for entry in reference::all(lua).iter().filter(|e| e.name.to_lowercase().contains(&filter)) {
                    if ui
                        .selectable_label(false, RichText::new(&entry.signature).monospace())
                        .on_hover_text(&entry.tooltip)
                        .clicked()
                    {
                        keyword = Some(entry.name.clone());
                    }
                }
            });
            if let Some(name) = keyword {
                e.tools.help.keyword = name;
                e.tools.help.open = true;
            }
        });
    }
    if e.tools.revert {
        let mut open = true;
        Floater::new(
            &format!("{id:?}_revert"),
            aurora_i18n::tr!("script-menu-revert"),
            ctx.content_rect().center(),
            Vec2::new(405.0, 130.0),
        )
        .fixed()
        .show(ctx, p, &mut open, |ui| {
            ui.label(aurora_i18n::tr!("script-revert-question"));
            ui.horizontal(|ui| {
                if flat_button(ui, p, aurora_i18n::tr!("script-menu-revert")).clicked() {
                    let end = e.source.chars().count();
                    if editing::replace(ctx, original_id, &mut e.source, 0..end, &e.baseline) {
                        clear_transient(e);
                    }
                    e.compile = e.baseline_compile;
                    e.experience.selected = e.experience.baseline;
                    e.tools.revert = false;
                }
                if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                    e.tools.revert = false;
                }
            });
        });
        e.tools.revert &= open;
    }
    if e.tools.incoming.is_some() {
        let mut open = true;
        Floater::new(
            &format!("{id:?}_file_conflict"),
            aurora_i18n::tr!("script-menu-open"),
            ctx.content_rect().center(),
            Vec2::new(420.0, 150.0),
        )
        .fixed()
        .show(ctx, p, &mut open, |ui| {
            ui.label(aurora_i18n::tr!("script-file-conflict"));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(e.can_edit && e.saving.is_none(), |ui| {
                        flat_button(ui, p, aurora_i18n::tr!("script-file-use"))
                    })
                    .inner
                    .clicked()
                    && let Some(source) = e.tools.incoming.take()
                {
                    let end = e.source.chars().count();
                    if editing::replace(ctx, original_id, &mut e.source, 0..end, &source) {
                        clear_transient(e);
                        e.tools.external_snapshot.clone_from(&e.source);
                        if e.tools.incoming_external {
                            actions.extend(e.save());
                        }
                    } else {
                        e.fail(aurora_i18n::tr!("script-selection-edit-failed"));
                    }
                }
                if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                    e.tools.incoming = None;
                }
            });
        });
        if !open {
            e.tools.incoming = None;
        }
    }
}

pub(super) fn search(
    ctx: &egui::Context,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    search: &mut Search,
    (parent_id, parent): (Id, egui::Rect),
    prefer_left: bool,
) {
    let id = visible_id(id, e.tools.processed);
    let cursor = editing::cursor(ctx, id);
    let editable = e.can_edit && e.loaded && e.saving.is_none() && e.loading.is_none() && !e.tools.processed && !e.colors.active();
    if let Some(mut ui) = e.tools.search_slot.take() {
        if search.focus {
            ctx.move_to_top(ui.layer_id());
        }
        search.controls(
            &mut ui,
            p,
            id,
            if e.tools.processed {
                &mut e.tools.processed_source
            } else {
                &mut e.source
            },
            editable,
            true,
        );
        e.tools.scroll_to_cursor |= cursor != editing::cursor(ctx, id);
        return;
    }
    let (pos, _overlap) = Search::placement(ctx, parent, e.tools.body_top, prefer_left);
    // Dependent Find follows its active script parent whether overlapping or
    // beside it. Do not force Find over unrelated windows when the editor is inactive.
    let owner = egui::LayerId::new(egui::Order::Middle, parent_id);
    let child = egui::LayerId::new(egui::Order::Middle, Id::unique(Search::WINDOW));
    ctx.set_sublayer(owner, child);
    // A keyboard-focused Find field can remain focused while another window
    // is explicitly raised. Only an actual interaction with this editor/find
    // pair (or the initial Find opening) should raise the pair again.
    let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
    let pressed_here = pressed.is_some_and(|at| matches!(ctx.layer_id_at(at), Some(layer) if layer == owner || layer == child));
    if (search.focus && pressed.is_none()) || pressed_here || ctx.is_being_dragged(child.id.with("move")) {
        ctx.move_to_top(owner);
    }
    search.show(
        ctx,
        p,
        id,
        if e.tools.processed {
            &mut e.tools.processed_source
        } else {
            &mut e.source
        },
        editable,
        pos,
    );
    e.tools.scroll_to_cursor |= cursor != editing::cursor(ctx, id);
}

pub(super) fn poll_files(ctx: &egui::Context, e: &mut Editor, id: Id, settings: &ScriptSettings, actions: &mut Vec<Action>) {
    if let Some(done) = e.tools.file_job.as_ref().and_then(|j| j.0.try_recv().ok()) {
        e.tools.file_job = None;
        e.tools.external_starting = false;
        match done {
            files::Done::Opened(source) if e.can_edit && e.loaded && e.saving.is_none() && e.source == e.tools.file_snapshot => {
                let end = e.source.chars().count();
                if editing::replace(ctx, id, &mut e.source, 0..end, &source) {
                    clear_transient(e);
                    e.good(aurora_i18n::tr!("script-file-opened"));
                } else {
                    e.fail(aurora_i18n::tr!("script-selection-edit-failed"));
                }
            }
            files::Done::Opened(source) => {
                e.tools.incoming = Some(source);
                e.tools.incoming_external = false;
            }
            files::Done::Saved => e.good(aurora_i18n::tr!("script-file-saved")),
            files::Done::External(watch) => {
                e.tools.external = Some(watch);
                e.tools.external_snapshot.clone_from(&e.tools.file_snapshot);
                e.good(aurora_i18n::tr!("script-external-started"));
            }
            files::Done::Failed(reason) => e.fail(reason),
            files::Done::Cancelled => {}
        }
    }
    let mut latest = None;
    if let Some(watch) = e.tools.external.as_ref() {
        for source in watch.changes.try_iter() {
            latest = Some(source);
        }
    }
    if let Some(result) = latest {
        match result {
            Ok(source) if e.can_edit && e.loaded && e.saving.is_none() && e.source == e.tools.external_snapshot => {
                let end = e.source.chars().count();
                if editing::replace(ctx, id, &mut e.source, 0..end, &source) {
                    clear_transient(e);
                    e.tools.external_snapshot.clone_from(&e.source);
                    if let Some(action) = e.save() {
                        actions.push(action);
                    }
                } else {
                    e.fail(aurora_i18n::tr!("script-selection-edit-failed"));
                }
            }
            Ok(source) => {
                e.tools.incoming = Some(source);
                e.tools.incoming_external = true;
            }
            Err(reason) => e.fail(reason),
        }
    }
    let _ = settings;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_running_checkbox_marks_unconfirmed_requests_as_requested() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let target = ScriptTarget {
            object: Uuid::from_u128(90),
            item: Uuid::from_u128(91),
        };
        let mut editors = super::super::Editors::default();
        editors.open(target, "Script".into(), true, true, 0);
        editors.documents[0].running = Some(false);

        let labels = |editor: &mut super::super::Editor| {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    let mut settings = ScriptSettings::default();
                    let mut actions = Vec::new();
                    let mut console_open = false;
                    footer(
                        ui,
                        &theme.palette(),
                        editor,
                        Id::unique("running_test"),
                        &mut settings,
                        &mut actions,
                        &mut console_open,
                    );
                },
            );
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        let editor = &mut editors.documents[0];
        let confirmed = labels(editor);
        assert!(confirmed.iter().any(|label| label == aurora_i18n::tr!("script-state-stopped")));

        editor.request_running(true);
        let pending = labels(editor);
        assert!(pending.iter().any(|label| label == aurora_i18n::tr!("script-running-requested")));

        editor.request_running(false);
        let pending = labels(editor);
        assert!(pending.iter().any(|label| label == aurora_i18n::tr!("script-stopped-requested")));

        editor.request_running(true);
        editor.running = Some(true);
        editor.requested_running = None;
        let confirmed = labels(editor);
        assert!(confirmed.iter().any(|label| label == aurora_i18n::tr!("script-state-running")));

        editor.compile_failed = true;
        editor.set_resume_running(false);
        let recovery = labels(editor);
        assert!(recovery.iter().any(|label| label == aurora_i18n::tr!("script-state-running")));
        assert!(!recovery.iter().any(|label| label == aurora_i18n::tr!("script-stopped-requested")));
    }

    #[test]
    fn script_reset_click_does_not_require_source_permissions_or_running_info() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        for (in_object, readable, editable, available, saving, expected) in [
            (true, false, false, true, false, true),
            (true, true, false, true, false, true),
            (true, true, true, true, false, true),
            (true, false, false, false, false, false),
            (true, true, true, true, true, false),
            (false, true, true, false, false, false),
        ] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let target = ScriptTarget {
                object: if in_object { Uuid::from_u128(9) } else { Uuid::nil() },
                item: Uuid::from_u128(10),
            };
            let _icons = crate::ui::icons::Icons::load(&ctx, None);
            let mut editors = super::super::Editors::default();
            editors.open(target, "Script".into(), readable, editable, 0);
            let e = &mut editors.documents[0];
            e.can_reset = available;
            if saving {
                e.saving = Some(super::super::PendingSave {
                    request: Uuid::from_u128(11),
                    source: String::new(),
                    compile: aurora_net::scripts::CompileTarget::Mono,
                    experience: None,
                    running: false,
                    recovery: false,
                    run_intent_revision: e.run_intent_revision,
                    clear_epoch: None,
                });
            }
            assert!(e.running.is_none());
            for _ in 0..3 {
                run_controls(&ctx, &p, e, Vec::new());
            }
            let (shapes, _) = run_controls(&ctx, &p, e, Vec::new());
            let position = icon_center(&shapes, "reload");
            if !in_object {
                assert!(position.is_none(), "inventory scripts have no Reset button");
                continue;
            }
            let pos = position.expect("object script Reset button");
            let mut reset = false;
            for pressed in [true, false] {
                let (_, actions) = run_controls(
                    &ctx,
                    &p,
                    e,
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
                reset |= actions.iter().any(|action| matches!(action, Action::Reset(t) if *t == target));
                assert!(!actions.iter().any(|action| matches!(action, Action::Save { .. })));
            }
            assert_eq!(
                reset, expected,
                "readable={readable}, editable={editable}, available={available}, saving={saving}"
            );
            assert!(e.source.is_empty());
            assert!(!e.can_save());
        }
    }

    #[test]
    fn pause_icon_toggles_running_without_source_permissions() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        for (running, editable, saving, expected) in [
            (Some(true), true, false, Some(false)),
            (Some(false), true, false, Some(true)),
            (Some(true), false, false, None),
            (None, true, false, None),
            (Some(true), true, true, None),
        ] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let target = ScriptTarget {
                object: Uuid::from_u128(9),
                item: Uuid::from_u128(10),
            };
            let _icons = crate::ui::icons::Icons::load(&ctx, None);
            let mut editors = super::super::Editors::default();
            editors.open(target, "Script".into(), true, editable, 0);
            let e = &mut editors.documents[0];
            e.running = running;
            if saving {
                e.saving = Some(super::super::PendingSave {
                    request: Uuid::from_u128(11),
                    source: String::new(),
                    compile: aurora_net::scripts::CompileTarget::Mono,
                    experience: None,
                    running: false,
                    recovery: false,
                    run_intent_revision: 0,
                    clear_epoch: None,
                });
            }
            for _ in 0..3 {
                run_controls(&ctx, &p, e, Vec::new());
            }
            let icon = if running == Some(true) {
                "player-pause-filled"
            } else {
                "player-play-filled"
            };
            let (shapes, _) = run_controls(&ctx, &p, e, Vec::new());
            let pos = icon_center(&shapes, icon).expect("object script pause icon");
            let mut toggled = None;
            for pressed in [true, false] {
                let (_, actions) = run_controls(
                    &ctx,
                    &p,
                    e,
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
                for action in &actions {
                    if let Action::Running { running, .. } = action {
                        toggled = Some(*running);
                    }
                }
                assert!(!actions.iter().any(|action| matches!(action, Action::Reset(_))));
                assert!(!actions.iter().any(|action| matches!(action, Action::Save { .. })));
            }
            assert_eq!(toggled, expected, "running={running:?}, editable={editable}, saving={saving}");
        }
    }

    #[test]
    fn experience_picker_matches_the_toolbar_button_height() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::from_u128(9),
            item: Uuid::from_u128(10),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        editors.open(target, "Script".into(), true, true, 0);
        let e = &mut editors.documents[0];
        e.running = Some(false);
        for _ in 0..3 {
            run_controls(&ctx, &p, e, Vec::new());
        }
        // Both rects come from exact allocations, not wrapper responses:
        // the picker and the Save button are sized 24 points tall, like
        // the icon buttons beside them.
        let picker = e.experience.combo_rect.map(|rect| rect.height()).expect("experience picker");
        let save = e.tools.control_save.map(|rect| rect.height()).expect("save button");
        assert_eq!(picker, 24.0, "picker height");
        assert_eq!(save, 24.0, "save height");
        let (shapes, _) = run_controls(&ctx, &p, e, Vec::new());
        for icon in ["player-play-filled", "reload", "device-floppy-filled", "chevron-down"] {
            assert!(icon_center(&shapes, icon).is_some(), "{icon} paints");
        }
    }

    #[test]
    fn format_menu_lists_the_moved_commands_and_toggles_word_wrap() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(10),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default {\n}\n".into()));
        let e = &mut editors.documents[0];
        let mut settings = ScriptSettings::default();
        assert!(settings.word_wrap);
        let mut prefs = Panels::default();
        let id = Id::unique("format_menu_test");
        let click = |pressed, pos| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        // A header frame over `header`: the shapes it paints and the
        // actions it asks for. The frame output is drained, never
        // dropped with textures unapplied.
        fn run_header(
            ctx: &egui::Context,
            p: &Palette,
            e: &mut Editor,
            settings: &mut ScriptSettings,
            prefs: &mut Panels,
            id: Id,
            events: Vec<egui::Event>,
        ) -> (Vec<egui::epaint::ClippedShape>, Vec<Action>) {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| header(ui, p, e, id, settings, prefs, &mut actions),
            );
            let shapes = std::mem::take(&mut output.shapes);
            output.textures_delta.clear();
            (shapes, actions)
        }
        let text_center = |shapes: &[egui::epaint::ClippedShape], needle: &str| {
            shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text.contains(needle) => {
                    Some(text.galley.rect.translate(text.pos.to_vec2()).center())
                }
                _ => None,
            })
        };
        // Closed menus show no rows.
        let (shapes, _) = run_header(&ctx, &p, e, &mut settings, &mut prefs, id, Vec::new());
        assert!(
            text_center(&shapes, aurora_i18n::tr!("script-preferences-word-wrap")).is_none(),
            "format shut"
        );
        // The moved commands live in Format now.
        let pos = text_center(&shapes, aurora_i18n::tr!("script-menu-format")).expect("format menu");
        run_header(&ctx, &p, e, &mut settings, &mut prefs, id, click(true, pos));
        run_header(&ctx, &p, e, &mut settings, &mut prefs, id, click(false, pos));
        let (shapes, _) = run_header(&ctx, &p, e, &mut settings, &mut prefs, id, Vec::new());
        assert!(
            text_center(&shapes, aurora_i18n::tr!("script-edit-indent")).is_some(),
            "indent moved"
        );
        assert!(
            text_center(&shapes, aurora_i18n::tr!("script-edit-line-comment")).is_some(),
            "comments moved"
        );
        assert!(
            text_center(&shapes, aurora_i18n::tr!("script-preferences-word-wrap")).is_some(),
            "wrap listed"
        );
        // The toggle flips the setting and persists it like Preferences.
        let pos = text_center(&shapes, aurora_i18n::tr!("script-preferences-word-wrap")).expect("wrap row");
        run_header(&ctx, &p, e, &mut settings, &mut prefs, id, click(true, pos));
        let (_, actions) = run_header(&ctx, &p, e, &mut settings, &mut prefs, id, click(false, pos));
        assert!(!settings.word_wrap, "wrap toggled off");
        assert!(
            actions.iter().any(|action| matches!(action, Action::SettingsChanged)),
            "wrap persists"
        );
        // Edit kept its rows but lost the moved ones.
        let (shapes, _) = run_header(&ctx, &p, e, &mut settings, &mut prefs, id, Vec::new());
        let pos = text_center(&shapes, aurora_i18n::tr!("script-menu-edit")).expect("edit menu");
        run_header(&ctx, &p, e, &mut settings, &mut prefs, id, click(true, pos));
        run_header(&ctx, &p, e, &mut settings, &mut prefs, id, click(false, pos));
        let (shapes, _) = run_header(&ctx, &p, e, &mut settings, &mut prefs, id, Vec::new());
        assert!(text_center(&shapes, aurora_i18n::tr!("script-fold-all")).is_some(), "fold stayed");
        assert!(
            text_center(&shapes, aurora_i18n::tr!("script-edit-indent")).is_none(),
            "indent gone from edit"
        );
    }

    #[test]
    fn hover_docs_tooltip_follows_the_pointer() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(10),
        };
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(
            request,
            target,
            Ok("default\n{\n    state_entry()\n    {\n        llSay(0, \"hi\");\n    }\n}\n".into()),
        );
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("hover_docs_tooltip");
        let mut frame = |events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    time: Some(time),
                    predicted_dt: 0.1,
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let mut output = frame(Vec::new(), 0.0);
        for step in 1..3 {
            output = frame(Vec::new(), step as f64 * 0.1);
        }
        // Rest the pointer mid-"llSay", as a reader would.
        let pointer = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.contains("llSay") => {
                    let at = t.galley.job.text.find("llSay").expect("word painted") + 2;
                    Some(
                        t.galley
                            .pos_from_cursor(egui::text::CCursor::new(at))
                            .translate(t.pos.to_vec2())
                            .center(),
                    )
                }
                _ => None,
            })
            .expect("llSay painted");
        let mut output = frame(vec![egui::Event::PointerMoved(pointer)], 0.3);
        // The docs popover waits for the hover to settle.
        std::thread::sleep(std::time::Duration::from_millis(600));
        for step in 4..=20 {
            output = frame(Vec::new(), step as f64 * 0.1);
        }
        let tooltip = output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text.starts_with("void llSay") => Some(t.pos),
            _ => None,
        });
        let tooltip = tooltip.expect("hover shows the llSay docs");
        assert!(
            (tooltip.y - pointer.y).abs() < 80.0,
            "tooltip at {tooltip:?} should follow the pointer at {pointer:?}, not the editor's bottom"
        );
        assert!(
            (tooltip.x - pointer.x).abs() < 60.0,
            "tooltip at {tooltip:?} should start at the pointer {pointer:?}"
        );
    }

    /// `body` with no document tabs of its own: these tests drive one
    /// editor's internals, the tab bar's own state is covered through
    /// `Editors::show` (ui/scripts.rs tests).
    fn run_body(
        ui: &mut egui::Ui,
        p: &Palette,
        e: &mut Editor,
        id: Id,
        settings: &mut ScriptSettings,
        prefs: &mut Panels,
        actions: &mut Vec<Action>,
    ) {
        let selected = None;
        let mut tabs_state = TabBarState::default();
        let _ = body(
            ui,
            p,
            e,
            id,
            None,
            None,
            None,
            settings,
            prefs,
            actions,
            &[],
            &selected,
            &mut tabs_state,
            &mut None,
            0,
            &mut ConsolePanelState::default(),
            &std::collections::VecDeque::new(),
        );
    }

    /// One `body` frame at `size` over a caller-kept console state:
    /// the frame output (the caller clears its texture delta), the
    /// bottom content reached, and the room there was before `body`.
    #[allow(clippy::too_many_arguments)]
    fn body_frame(
        ctx: &egui::Context,
        p: &Palette,
        e: &mut Editor,
        id: Id,
        settings: &mut ScriptSettings,
        prefs: &mut Panels,
        size: Vec2,
        events: Vec<egui::Event>,
        console: &mut ConsolePanelState,
    ) -> (egui::FullOutput, f32, egui::Rect) {
        let mut bottom = 0.0;
        let mut bounds = egui::Rect::NOTHING;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                bounds = ui.available_rect_before_wrap();
                let selected = None;
                let mut tabs_state = TabBarState::default();
                let mut actions = Vec::new();
                let _ = body(
                    ui,
                    p,
                    e,
                    id,
                    None,
                    None,
                    None,
                    settings,
                    prefs,
                    &mut actions,
                    &[],
                    &selected,
                    &mut tabs_state,
                    &mut None,
                    0,
                    console,
                    &std::collections::VecDeque::new(),
                );
                bottom = ui.min_rect().bottom();
            },
        );
        (output, bottom, bounds)
    }

    /// Press and release the pointer at `pos` over `body` frames.
    #[allow(clippy::too_many_arguments)]
    fn click_step(
        ctx: &egui::Context,
        p: &Palette,
        e: &mut Editor,
        id: Id,
        settings: &mut ScriptSettings,
        prefs: &mut Panels,
        size: Vec2,
        pos: egui::Pos2,
        console: &mut ConsolePanelState,
    ) {
        for pressed in [true, false] {
            let (mut out, _, _) = body_frame(
                ctx,
                p,
                e,
                id,
                settings,
                prefs,
                size,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                console,
            );
            out.textures_delta.clear();
        }
    }

    /// A loaded editor of its own to drive `body` frames over.
    fn path_editor(name: &str, source: &str, compile: aurora_net::scripts::CompileTarget) -> Editor {
        let target = aurora_net::scripts::ScriptTarget {
            object: uuid::Uuid::nil(),
            item: uuid::Uuid::from_u128(77),
        };
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, name.into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok(source.into()));
        let mut e = editors.documents.into_iter().next().expect("the editor");
        e.compile = compile;
        e.tools.focus_start = false;
        e
    }

    /// Centre and colour of the painted text exactly `label` inside
    /// `row`, through nested shape layers.
    fn path_text(shapes: &[egui::epaint::ClippedShape], label: &str, row: egui::Rect) -> Option<(egui::Pos2, egui::Color32)> {
        fn find(shape: &egui::Shape, label: &str, row: egui::Rect) -> Option<(egui::Pos2, egui::Color32)> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == label => {
                    let center = t.pos + t.galley.size() / 2.0;
                    if row.contains(center) {
                        // Match egui's text paint order: override, then section colour, then fallback.
                        let color = t.override_text_color.unwrap_or_else(|| {
                            t.galley
                                .job
                                .sections
                                .first()
                                .map(|section| section.format.color)
                                .filter(|&c| c != egui::Color32::PLACEHOLDER)
                                .unwrap_or(t.fallback_color)
                        });
                        Some((center, color))
                    } else {
                        None
                    }
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label, row)),
                _ => None,
            }
        }
        shapes.iter().find_map(|s| find(&s.shape, label, row))
    }

    /// Char index of the start of 0-based line `line` of `source`.
    fn line_start(source: &str, line: usize) -> usize {
        source.split('\n').take(line).map(|text| text.chars().count() + 1).sum()
    }

    #[test]
    fn path_row_shows_the_caret_path_and_jumps_by_clicking_a_step() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let source = "default {\n    touch_start(integer n) {\n        if (n > 0) {\n            llSay(0, \"hi\");\n        }\n    }\n}\n";
        let mut e = path_editor("CrumbScript", source, aurora_net::scripts::CompileTarget::Mono);
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let mut console = ConsolePanelState::default();
        let id = Id::unique("path_click");
        let deep = line_start(source, 3);
        let size = Vec2::new(800.0, 600.0);
        // One warmup frame first: the text field exists and can
        // take the caret the select below gives it.
        let (mut warmup, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
        warmup.textures_delta.clear();
        editing::select(&ctx, id, deep..deep, true);
        let mut output = {
            let mut last = None;
            for _ in 0..3 {
                let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
                out.textures_delta.clear();
                last = Some(out);
            }
            last.expect("frames")
        };
        let row = e.tools.path_rect.expect("the path row shows");
        assert!(path_text(&output.shapes, "CrumbScript", row).is_some(), "the script name shows");
        let (inner_pos, inner_color) = path_text(&output.shapes, "if (n > 0)", row).expect("the innermost header shows");
        assert_eq!(inner_color, p.violet_light, "the innermost header uses the selected control color");
        let (_, outer_color) = path_text(&output.shapes, "touch_start(integer n)", row).expect("the outer header shows");
        assert_eq!(outer_color, p.muted, "outer headers are muted");
        output.textures_delta.clear();

        click_step(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, inner_pos, &mut console);
        let (out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
        output = out;
        assert_eq!(
            editing::cursor(&ctx, id).primary.index.0,
            line_start(source, 2),
            "clicking the if step lands the caret on its line"
        );
        // The caret now stands on the if's line, so the touch block is
        // the innermost step: clicking it lands on its own line.
        let row = e.tools.path_rect.expect("the path row still shows");
        let (outer_pos, _) = path_text(&output.shapes, "touch_start(integer n)", row).expect("the touch header shows");
        click_step(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, outer_pos, &mut console);
        assert_eq!(
            editing::cursor(&ctx, id).primary.index.0,
            line_start(source, 1),
            "clicking the touch step lands the caret on its line"
        );
    }

    #[test]
    fn path_row_shows_the_function_on_its_own_line() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let source = "// Edit the call to clear the local warning.\ndefault\n{\n    state_entry()\n    {\n        llSay(PUBLIC_CHANNEL);\n    }\n}\n";
        let mut e = path_editor("Demo script", source, aurora_net::scripts::CompileTarget::Mono);
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let mut console = ConsolePanelState::default();
        let id = Id::unique("path_own_line");
        let size = Vec2::new(660.0, 520.0);
        let (mut warmup, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
        // Click on the llSay line, as a user would: find its painted
        // text shape and press/release over the call.
        fn find_in(shapes: &[egui::Shape], at: usize) -> Option<egui::Pos2> {
            for shape in shapes {
                match shape {
                    egui::Shape::Text(t) if t.galley.job.text.contains("llSay(PUBLIC_CHANNEL)") => {
                        return Some(t.pos + t.galley.pos_from_cursor(egui::text::CCursor::new(at)).min.to_vec2() + Vec2::new(2.0, 2.0));
                    }
                    egui::Shape::Vec(inner) => {
                        if let Some(found) = find_in(inner, at) {
                            return Some(found);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        fn find_llsay(shapes: &[egui::epaint::ClippedShape], at: usize) -> Option<egui::Pos2> {
            shapes.iter().find_map(|s| find_in(std::slice::from_ref(&s.shape), at))
        }
        let click = find_llsay(&warmup.shapes, line_start(source, 5) + 14).expect("the llSay line is painted");
        warmup.textures_delta.clear();
        for events in [
            vec![egui::Event::PointerMoved(click)],
            vec![egui::Event::PointerButton {
                pos: click,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::PointerButton {
                pos: click,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, events, &mut console);
            out.textures_delta.clear();
        }
        let mut output = {
            let mut last = None;
            for _ in 0..3 {
                let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
                out.textures_delta.clear();
                last = Some(out);
            }
            last.expect("frames")
        };
        let row = e.tools.path_rect.expect("the path row shows");
        assert_eq!(e.tools.position.0, 5, "the caret is on the llSay line: {:?}", e.tools.position);
        let (_, color) = path_text(&output.shapes, "state_entry()", row).expect("the function on its own line shows");
        assert_eq!(color, p.violet_light, "it is the active step");
        output.textures_delta.clear();
    }

    #[test]
    fn path_row_leads_with_the_container_name() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let source = "default\n{\n    state_entry()\n    {\n        llSay(0, \"hi\");\n    }\n}\n";
        let mut e = path_editor("Door script", source, aurora_net::scripts::CompileTarget::Mono);
        e.container = "Front Door".into();
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let mut console = ConsolePanelState::default();
        let id = Id::unique("path_container");
        let size = Vec2::new(800.0, 600.0);
        let (mut warmup, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
        warmup.textures_delta.clear();
        let caret = line_start(source, 4) + 10;
        editing::select(&ctx, id, caret..caret, true);
        let mut output = None;
        for _ in 0..3 {
            let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
            out.textures_delta.clear();
            output = Some(out);
        }
        let output = output.expect("frames");
        let row = e.tools.path_rect.expect("the path row shows");
        let (container_pos, _) = path_text(&output.shapes, "Front Door", row).expect("the container shows");
        let (name_pos, _) = path_text(&output.shapes, "Door script", row).expect("the script name shows");
        assert!(container_pos.x < name_pos.x, "the container leads the path");
    }

    #[test]
    fn path_row_shrinks_the_middle_instead_of_overflowing_a_narrow_pane() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let source = "default {\n    touch_start(integer touched_number_of_prims) {\n        if (touched_number_of_prims > some_other_long_named_value_here) {\n            llSay(0, \"hi\");\n        }\n    }\n}\n";
        let mut e = path_editor(
            "AVeryLongScriptNameForTheFrontDoor",
            source,
            aurora_net::scripts::CompileTarget::Mono,
        );
        e.container = "A Very Long Object Name Holding This Script".into();
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let mut console = ConsolePanelState::default();
        let id = Id::unique("path_elide");
        let size = Vec2::new(430.0, 520.0);
        let (mut warmup, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
        warmup.textures_delta.clear();
        let caret = line_start(source, 3) + 10;
        editing::select(&ctx, id, caret..caret, true);
        let mut output = None;
        for _ in 0..3 {
            let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
            out.textures_delta.clear();
            output = Some(out);
        }
        let output = output.expect("frames");
        let row = e.tools.path_rect.expect("the path row shows");
        // Nothing painted in the row crosses its right edge.
        fn row_texts(shapes: &[egui::Shape], row: egui::Rect, out: &mut Vec<(String, f32)>) {
            for shape in shapes {
                match shape {
                    egui::Shape::Text(t) if row.contains(t.pos + Vec2::new(1.0, 1.0)) => {
                        out.push((t.galley.job.text.clone(), t.pos.x + t.galley.size().x));
                    }
                    egui::Shape::Vec(inner) => row_texts(inner, row, out),
                    _ => {}
                }
            }
        }
        let mut texts = Vec::new();
        let top: Vec<egui::Shape> = output.shapes.iter().map(|s| s.shape.clone()).collect();
        row_texts(&top, row, &mut texts);
        assert!(!texts.is_empty(), "the path row paints text");
        for (text, right) in &texts {
            assert!(
                *right <= row.right() + 1.0,
                "{text:?} ends at {right}, past the row's right edge {}",
                row.right()
            );
        }
        // The middle folded into the chip, and the innermost step is
        // still there, middle-elided rather than dropped.
        assert!(path_text(&output.shapes, "…", row).is_some(), "the folded middle shows as the chip");
        let innermost = texts
            .iter()
            .find(|(text, _)| text.starts_with("if (touched") && text.contains('…'))
            .expect("the innermost header shows middle-elided");
        assert!(
            innermost.0.ends_with("here)"),
            "the elided innermost keeps its tail: {}",
            innermost.0
        );
    }

    #[test]
    fn clicking_the_container_crumb_marks_the_object_or_its_folder() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let source = "default\n{\n    state_entry()\n    {\n        llSay(0, \"hi\");\n    }\n}\n";
        // (object, inventory folder, pick expected): an object
        // script's crumb selects the object, an inventory script's
        // opens its folder, and neither is clickable without either.
        let cases = [
            (uuid::Uuid::from_u128(9), uuid::Uuid::nil(), true),
            (uuid::Uuid::nil(), uuid::Uuid::from_u128(10), true),
            (uuid::Uuid::nil(), uuid::Uuid::nil(), false),
        ];
        for (at, (object, folder, want_pick)) in cases.into_iter().enumerate() {
            let mut e = path_editor("Door script", source, aurora_net::scripts::CompileTarget::Mono);
            e.target.object = object;
            e.container = "Front Door".into();
            e.container_folder = folder;
            let mut settings = ScriptSettings::default();
            let mut prefs = Panels::default();
            let mut console = ConsolePanelState::default();
            let id = Id::unique(format!("path_container_{at}"));
            let size = Vec2::new(800.0, 600.0);
            let (mut warmup, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
            warmup.textures_delta.clear();
            let caret = line_start(source, 4) + 10;
            editing::select(&ctx, id, caret..caret, true);
            let mut output = None;
            for _ in 0..3 {
                let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
                out.textures_delta.clear();
                output = Some(out);
            }
            let output = output.expect("frames");
            let row = e.tools.path_rect.expect("the path row shows");
            let (container_pos, _) = path_text(&output.shapes, "Front Door", row).expect("the container shows");
            click_step(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, container_pos, &mut console);
            assert_eq!(
                e.tools.container_pick, want_pick,
                "the container crumb picks its object or folder, and nothing without either"
            );
        }
    }

    #[test]
    fn problems_title_shows_the_severity_count_only_when_there_are_problems() {
        fn find_text(shapes: &[egui::epaint::ClippedShape], label: &str) -> Option<egui::Color32> {
            fn find(shape: &egui::Shape, label: &str) -> Option<egui::Color32> {
                match shape {
                    egui::Shape::Text(t) if t.galley.job.text == label => Some(t.override_text_color.unwrap_or_else(|| {
                        t.galley
                            .job
                            .sections
                            .first()
                            .map(|section| section.format.color)
                            .filter(|&c| c != egui::Color32::PLACEHOLDER)
                            .unwrap_or(t.fallback_color)
                    })),
                    egui::Shape::Vec(inner) => inner.iter().find_map(|s| find(s, label)),
                    _ => None,
                }
            }
            shapes.iter().find_map(|s| find(&s.shape, label))
        }
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut e = path_editor(
            "CountScript",
            "default {\n    state_entry() {\n        llSay(0, \"hi\");\n    }\n}\n",
            aurora_net::scripts::CompileTarget::Mono,
        );
        assert_eq!(problems_count(&e), 0);
        e.errors = (0..42).map(|i| format!("(2, {i}) error {i}")).collect();
        assert_eq!(problems_count(&e), 42);
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let mut console = ConsolePanelState::default();
        let id = Id::unique("problems_count");
        let size = Vec2::new(800.0, 600.0);
        let mut output = None;
        for _ in 0..3 {
            let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
            out.textures_delta.clear();
            output = Some(out);
        }
        let output = output.expect("frames");
        assert_eq!(
            find_text(&output.shapes, "42"),
            Some(p.danger),
            "the count shows in the compiler severity colour"
        );
    }

    #[test]
    fn path_row_reserves_its_height_and_gives_way_in_a_short_window() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let source = "default {\n    touch_start(integer n) {\n        if (n > 0) {\n            llSay(0, \"hi\");\n        }\n    }\n}\n";
        let mut e = path_editor("CrumbScript", source, aurora_net::scripts::CompileTarget::Mono);
        let mut settings = ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        e.tools.has_processed = true;
        e.tools.processed_source = source.into();
        let mut prefs = Panels::default();
        let mut console = ConsolePanelState::default();
        let id = Id::unique("path_height");
        let deep = line_start(source, 3);
        editing::select(&ctx, id, deep..deep, true);
        let size = Vec2::new(800.0, 600.0);
        // Every combination of console and view fills the window
        // exactly and keeps its row: nothing grows or shrinks.
        for (open, processed) in [(true, false), (false, false), (false, true), (true, true)] {
            console.open = open;
            e.tools.processed = processed;
            let mut output = None;
            let mut bottom = 0.0;
            let mut bounds = egui::Rect::NOTHING;
            for _ in 0..3 {
                let (mut out, reached, room) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
                out.textures_delta.clear();
                output = Some(out);
                bottom = reached;
                bounds = room;
            }
            let output = output.expect("frames");
            assert!(
                (bounds.bottom() - bottom).abs() < 1.0,
                "console={open} processed={processed}: {bounds:?} / {bottom}"
            );
            let row = e.tools.path_rect.expect("the path row shows");
            let source_rect = e.tools.source_rect.expect("the source frame");
            assert_eq!(row.height(), PATH_ROW_H);
            assert!(
                source_rect.contains(row.center()),
                "the path row sits inside the bottom of the source frame: {row:?} in {source_rect:?}"
            );
            if let Some(map) = e.tools.overview_rect {
                assert!(
                    row.top() >= map.bottom() - 0.5,
                    "the path row runs under the minimap: {row:?} vs {map:?}"
                );
            }
            assert!(
                path_text(&output.shapes, aurora_i18n::tr!("script-tab-source"), row).is_some(),
                "the Source word shows at the right end"
            );
            assert!(
                path_text(&output.shapes, aurora_i18n::tr!("script-tab-processed"), row).is_some(),
                "the Preprocessed word shows at the right end"
            );
            let active = if processed {
                aurora_i18n::tr!("script-tab-processed")
            } else {
                aurora_i18n::tr!("script-tab-source")
            };
            assert_eq!(path_text(&output.shapes, active, row).expect("active view").1, p.violet_light);
        }
        // Too short for the row over the source minimum (with the
        // console open, source height can drop below 48 + 22): the row
        // is absent, and what is drawn stops creeping frame over frame.
        console.open = true;
        e.tools.processed = false;
        let tiny = Vec2::new(800.0, 140.0);
        let mut bottoms = Vec::new();
        let mut output = None;
        for _ in 0..4 {
            let (mut out, reached, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, tiny, Vec::new(), &mut console);
            out.textures_delta.clear();
            output = Some(out);
            bottoms.push(reached);
            assert!(e.tools.path_rect.is_none(), "the row gives way in a short window");
        }
        let kept = bottoms.len();
        assert!(
            (bottoms[kept - 1] - bottoms[kept - 2]).abs() < 1.0,
            "the drawn bottom stops growing: {bottoms:?}"
        );
        let output = output.expect("frames");
        let source_rect = e.tools.source_rect.expect("the source frame");
        let band = egui::Rect::from_min_max(
            egui::pos2(source_rect.left(), source_rect.bottom() - PATH_ROW_H - 4.0),
            source_rect.max,
        );
        assert!(
            path_text(&output.shapes, "if (n > 0)", band).is_none(),
            "no path step is drawn at the bottom of the source"
        );
    }

    #[test]
    fn lua_path_row_shows_the_function_without_a_view_switch() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let source = "local x = 1\nlocal function spin(dur)\n    if dur then\n        tick();\n    end\nend\n";
        let mut e = path_editor("LuaScript", source, aurora_net::scripts::CompileTarget::Luau);
        let mut settings = ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        e.tools.has_processed = true;
        e.tools.processed_source = "generated\n".into();
        e.tools.processed = true;
        let mut prefs = Panels::default();
        let mut console = ConsolePanelState::default();
        let id = Id::unique("path_lua");
        let deep = line_start(source, 3);
        let size = Vec2::new(800.0, 600.0);
        let (mut warmup, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
        warmup.textures_delta.clear();
        editing::select(&ctx, id, deep..deep, true);
        let mut output = None;
        for _ in 0..3 {
            let (mut out, _, _) = body_frame(&ctx, &p, &mut e, id, &mut settings, &mut prefs, size, Vec::new(), &mut console);
            out.textures_delta.clear();
            output = Some(out);
        }
        let output = output.expect("frames");
        let row = e.tools.path_rect.expect("the path row shows");
        assert!(path_text(&output.shapes, "spin", row).is_some(), "the function step shows");
        assert!(
            path_text(&output.shapes, aurora_i18n::tr!("script-tab-source"), row).is_none(),
            "a Lua script has no Source word"
        );
        assert!(
            path_text(&output.shapes, aurora_i18n::tr!("script-tab-processed"), row).is_none(),
            "a Lua script has no Preprocessed word"
        );
        assert!(!e.tools.processed, "the processed view is cleared for Lua");
    }

    /// One toolbar frame over `controls`: the shapes it paints and the
    /// actions it asks for. The frame output is drained, never dropped
    /// with textures unapplied.
    fn run_controls(
        ctx: &egui::Context,
        p: &Palette,
        e: &mut Editor,
        events: Vec<egui::Event>,
    ) -> (Vec<egui::epaint::ClippedShape>, Vec<Action>) {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| {
                controls(ui, p, e, &mut actions);
            },
        );
        let shapes = std::mem::take(&mut output.shapes);
        output.textures_delta.clear();
        (shapes, actions)
    }

    /// Centre of the painted `icon` glyph, found by its texture: the
    /// toolbar icon buttons paint no text, and wrapper responses span
    /// their whole row, so shapes are the only way to find them.
    fn icon_center(shapes: &[egui::epaint::ClippedShape], icon: &str) -> Option<egui::Pos2> {
        let texture = crate::ui::icons::global(icon)?.id();
        shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id == texture => Some(mesh.calc_bounds().center()),
            _ => None,
        })
    }

    #[test]
    fn word_wrap_reflows_without_changing_source_selection_or_line_numbers() {
        use crate::theme::Theme;
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let original = format!(
            "// {}\nstring value = \"{}\";\nllOwnerSay(value);",
            "é long comment ".repeat(12),
            "x".repeat(140)
        );
        for (object, editable, processed) in [(false, true, false), (true, true, false), (false, false, false), (true, true, true)] {
            let ctx = egui::Context::default();
            let theme = Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let target = ScriptTarget {
                object: if object { Uuid::from_u128(9) } else { Uuid::nil() },
                item: Uuid::from_u128(10),
            };
            let mut editors = super::super::Editors::default();
            let request = editors.open(target, "Wrapping".into(), true, editable, 0).expect("load");
            editors.loaded(request, target, Ok(original.clone()));
            let e = &mut editors.documents[0];
            e.tools.reset_history = false;
            e.tools.focus_start = false;
            e.tools.processed = processed;
            e.tools.processed_source.clone_from(&original);
            let id = Id::unique("wrapping_source");
            let text_id = visible_id(id, processed);
            editing::select(&ctx, text_id, 3..12, true);
            let selection = editing::cursor(&ctx, text_id);
            let mut narrow_rows = 0;
            for (wrap, width) in [(false, 320.0), (true, 320.0), (true, 540.0), (false, 320.0), (true, 320.0)] {
                let settings = ScriptSettings {
                    word_wrap: wrap,
                    ..Default::default()
                };
                let mut frame = || {
                    ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 900.0))),
                            focused: true,
                            ..Default::default()
                        },
                        |ui| source(ui, &p, e, id, &settings, 800.0, &Search::default(), false),
                    )
                };
                for _ in 0..2 {
                    frame().textures_delta.clear();
                }
                let mut output = frame();
                let texts: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Text(text) => Some(text),
                        _ => None,
                    })
                    .collect();
                let galley = &texts
                    .iter()
                    .find(|text| text.galley.job.text == original)
                    .expect("source galley")
                    .galley;
                if wrap {
                    assert!(galley.size().x <= width - 64.0, "wrapped width: {:?} / {width}", galley.size());
                    assert!(galley.rows.len() > 3);
                    if width == 320.0 {
                        narrow_rows = galley.rows.len();
                    } else {
                        assert!(galley.rows.len() < narrow_rows, "resizing must reflow the source");
                    }
                } else {
                    assert_eq!(galley.rows.len(), 3);
                    assert!(galley.size().x > width);
                }
                let numbers: Vec<_> = texts.iter().filter_map(|text| text.galley.job.text.parse::<usize>().ok()).collect();
                assert_eq!(numbers, [0, 1, 2], "one number per source line, never on a continuation");
                assert_eq!(
                    editing::cursor(&ctx, text_id),
                    selection,
                    "wrap={wrap}, width={width}, editable={editable}, processed={processed}"
                );
                assert_eq!(e.source, original);
                assert!(!e.dirty());
                output.textures_delta.clear();
            }
        }
    }

    #[test]
    fn resizing_fills_the_editor_without_painting_the_gutter_over_the_footer() {
        use crate::theme::Theme;
        for object in [false, true] {
            let ctx = egui::Context::default();
            let theme = Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let target = aurora_net::scripts::ScriptTarget {
                object: if object { uuid::Uuid::from_u128(9) } else { uuid::Uuid::nil() },
                item: uuid::Uuid::from_u128(10),
            };
            let mut editors = super::super::Editors::default();
            let request = editors.open(target, "Resize".into(), true, true, 0).unwrap();
            editors.loaded(request, target, Ok("default {\n    event() {\n        code;\n    }\n}".into()));
            let e = &mut editors.documents[0];
            let mut settings = ScriptSettings::default();
            let mut prefs = Panels::default();
            let short_source = "default {\n    event() {\n        code;\n    }\n}";
            let long_source = format!("// {}\n{short_source}", "long line ".repeat(100));
            for size in [Vec2::new(660.0, 440.0), Vec2::new(1100.0, 880.0), Vec2::new(520.0, 380.0)] {
                for (source, folded) in [(short_source, false), (short_source, true), (long_source.as_str(), false)] {
                    e.source = source.into();
                    e.folding.sync(&e.source, None);
                    if folded {
                        e.folding.collapse_all();
                    } else {
                        e.folding.expand_all();
                    }
                    let mut bounds = egui::Rect::NOTHING;
                    let mut bottom = 0.0;
                    let mut frame = || {
                        ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                                ..Default::default()
                            },
                            |ui| {
                                bounds = ui.available_rect_before_wrap();
                                run_body(ui, &p, e, Id::unique("resize_source"), &mut settings, &mut prefs, &mut vec![]);
                                bottom = ui.min_rect().bottom();
                            },
                        )
                    };
                    // read_response exposes the previous frame's widget geometry.
                    for _ in 0..2 {
                        let mut warmup = frame();
                        warmup.textures_delta.clear();
                    }
                    let mut output = frame();
                    let background = settings.color(ColorRole::Background, &p);
                    let rectangles: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::epaint::Shape::Rect(rect) if rect.fill == background => Some(rect.rect),
                            _ => None,
                        })
                        .collect();
                    let editor = rectangles
                        .iter()
                        .max_by(|a, b| a.area().total_cmp(&b.area()))
                        .expect("editor background");
                    let gutter = rectangles.iter().find(|rect| (rect.width() - 56.0).abs() < 0.5).expect("gutter");
                    let input = ctx.read_response(Id::unique("resize_source")).expect("source input");
                    assert!(
                        input.rect.height() + 8.0 >= gutter.height() - 0.5,
                        "clickable editor: {:?} / {editor:?}",
                        input.rect
                    );
                    assert!(editor.height() > if size.y > 800.0 { 600.0 } else { 120.0 }, "{editor:?}");
                    let path_h = e.tools.path_rect.map_or(0.0, |r| r.height());
                    assert!(
                        (0.0..25.0).contains(&(editor.bottom() - path_h - gutter.bottom())),
                        "{editor:?} / {gutter:?} (path_h={path_h})"
                    );
                    assert!(
                        (bounds.bottom() - bottom).abs() < 1.0,
                        "unused/overflowing space: {bounds:?} / {bottom}"
                    );
                    output.textures_delta.clear();
                }
            }
        }
    }

    #[test]
    fn commands_enforce_permissions_and_processed_selection_does_not_replace_the_source_cursor() {
        let target = aurora_net::scripts::ScriptTarget {
            object: uuid::Uuid::nil(),
            item: uuid::Uuid::from_u128(10),
        };
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Main".into(), true, false, 0).unwrap();
        editors.loaded(request, target, Ok("éあ original".into()));
        let e = &mut editors.documents[0];
        let ctx = egui::Context::default();
        let id = Id::unique("commands");
        let settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let mut actions = vec![];
        editing::select(&ctx, id, 0..2, false);
        assert!(enabled(Command::Copy, e, &ctx, id));
        assert!(!enabled(Command::Cut, e, &ctx, id));
        assert!(!enabled(Command::Export, e, &ctx, id), "a read-only script saves no file");
        run(Command::Cut, e, &ctx, id, &settings, &mut prefs, &mut actions);
        run(Command::Paste, e, &ctx, id, &settings, &mut prefs, &mut actions);
        assert_eq!(e.source, "éあ original");
        assert!(actions.is_empty());
        e.can_edit = true;
        assert!(enabled(Command::Export, e, &ctx, id), "an editable script saves to a file");
        // #5040: Paste is played into the editable source by the shared text
        // menu, as Ctrl+V, never read from the clipboard during the click
        run(Command::Paste, e, &ctx, id, &settings, &mut prefs, &mut actions);
        assert!(matches!(actions.as_slice(), [Action::Paste(field)] if *field == id));
        actions.clear();
        e.tools.processed = true;
        e.tools.processed_source = "generated source with different length".into();
        run(Command::SelectAll, e, &ctx, id, &settings, &mut prefs, &mut actions);
        assert_eq!(
            editing::cursor(&ctx, visible_id(id, true)).as_sorted_char_range().end.0,
            e.tools.processed_source.chars().count()
        );
        assert_eq!(editing::cursor(&ctx, id).as_sorted_char_range().end.0, 2);
        assert!(!enabled(Command::Paste, e, &ctx, id));
        assert!(!enabled(Command::Cut, e, &ctx, id));
        assert_eq!(e.source, "éあ original");
    }

    #[test]
    fn a_drag_selection_held_past_the_view_scrolls_the_source_like_the_legacy_viewer() {
        use crate::theme::Theme;
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let original: String = (0..300).map(|i| format!("llOwnerSay(\"line {i}\");\n")).collect();
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(10),
        };
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Drag".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok(original.clone()));
        let e = &mut editors.documents[0];
        e.tools.reset_history = false;
        e.tools.focus_start = false;
        let id = Id::unique("drag_autoscroll_source");
        let settings = ScriptSettings::default();
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, e: &mut Editor| {
            time += 1.0 / 60.0;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 400.0))),
                    focused: true,
                    time: Some(time),
                    predicted_dt: 1.0 / 60.0,
                    events,
                    ..Default::default()
                },
                |ui| source(ui, &p, e, id, &settings, 200.0, &Search::default(), false),
            )
            .textures_delta
            .clear();
        };
        let line = |ctx: &egui::Context| editing::position(&original, editing::cursor(ctx, id).primary.index.0).0;
        for _ in 0..3 {
            frame(Vec::new(), e);
        }
        let start = egui::pos2(150.0, 20.0);
        frame(vec![egui::Event::PointerMoved(start)], e);
        let press = |pressed| egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![press(true)], e);
        let anchor = editing::cursor(&ctx, id).primary.index;
        // Inside the view, the selection follows the pointer and nothing scrolls.
        frame(vec![egui::Event::PointerMoved(egui::pos2(150.0, 100.0))], e);
        let inside = line(&ctx);
        for _ in 0..10 {
            frame(Vec::new(), e);
        }
        assert_eq!(line(&ctx), inside, "no scroll away from the edges");
        // Below the view, held still: the source scrolls and the selection grows.
        frame(vec![egui::Event::PointerMoved(egui::pos2(150.0, 300.0))], e);
        let past = line(&ctx);
        for _ in 0..60 {
            frame(Vec::new(), e);
        }
        let after_one_second = line(&ctx);
        assert!(after_one_second > past + 3, "{past} -> {after_one_second}");
        for _ in 0..600 {
            frame(Vec::new(), e);
        }
        assert_eq!(line(&ctx), 300, "the selection reaches the end of the script");
        // Back above the view: it scrolls up again, still selecting from the start.
        frame(vec![egui::Event::PointerMoved(egui::pos2(150.0, -20.0))], e);
        let top = line(&ctx);
        for _ in 0..60 {
            frame(Vec::new(), e);
        }
        assert!(line(&ctx) < top, "{top} -> {}", line(&ctx));
        frame(vec![press(false)], e);
        let selection = editing::cursor(&ctx, id);
        assert_eq!(selection.secondary.index, anchor, "the selection still starts where the drag began");
        assert_eq!(e.source, original);
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn completion_popup_opens_on_typing_escape_dismisses_and_enter_accepts() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(11),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default\n{\n    state_entry()\n    {\n        llSa".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("completion_popup_test");
        let end = e.source.chars().count();
        editing::select(&ctx, id, end..end, true);
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let signature_shown = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text.starts_with("void llSay") || t.galley.job.text.starts_with("integer llSameGroup")))
        };
        frame(e, vec![], 0.0);
        frame(e, vec![], 0.1);
        let out = frame(e, vec![egui::Event::Text("y".into())], 0.2);
        assert!(signature_shown(&out), "typing the last letter opens the list");
        let out = frame(e, vec![key(egui::Key::Escape)], 0.3);
        assert!(!signature_shown(&out), "Escape dismisses it for this word");
        let out = frame(e, vec![key(egui::Key::Backspace)], 0.4);
        assert!(
            signature_shown(&out),
            "erasing back to another word reopens it: source={:?} items={:?} caret={:?}",
            e.source,
            e.tools
                .popup
                .as_ref()
                .map(|p| p.items.iter().map(|c| (c.name.clone(), c.signature.clone())).collect::<Vec<_>>()),
            editing::cursor(&ctx, id)
        );
        frame(e, vec![key(egui::Key::Enter)], 0.5);
        assert!(e.source.ends_with("llSameGroup("), "accepted with its call opener: {}", e.source);
        assert!(e.tools.popup.is_none(), "accepting closes the list");
        // a caret merely landing in a word opens nothing
        let out = frame(e, vec![], 0.6);
        assert!(!signature_shown(&out));
    }

    #[test]
    fn snippet_fill_selects_placeholders_in_order_and_escape_ends_it() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(12),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default\n{\n    state_entry()\n    {\n        f".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("snippet_fill_test");
        let end = e.source.chars().count();
        editing::select(&ctx, id, end..end, true);
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let selected_text = |e: &Editor| {
            let [a, b] = editing::cursor(&ctx, id).sorted_cursors();
            e.source.chars().skip(a.index.0).take(b.index.0 - a.index.0).collect::<String>()
        };
        frame(e, vec![], 0.0);
        frame(e, vec![egui::Event::Text("o".into())], 0.1);
        frame(e, vec![key(egui::Key::Enter)], 0.2);
        assert!(e.source.contains("for (integer i = 0; i < count; ++i)"), "{}", e.source);
        assert!(e.tools.snippet.is_some(), "the fill is active");
        assert_eq!(selected_text(e), "count", "the count placeholder is selected first");
        frame(e, vec![key(egui::Key::Tab)], 0.3);
        assert_eq!(selected_text(e), "", "Tab walks to the body placeholder");
        frame(
            e,
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            }],
            0.4,
        );
        assert_eq!(selected_text(e), "count", "Shift+Tab walks back");
        frame(e, vec![key(egui::Key::Escape)], 0.5);
        assert!(
            e.tools.snippet.is_none(),
            "Escape ends the fill at once: snippet={} popup={} focus={}",
            e.tools.snippet.is_some(),
            e.tools.popup.is_some(),
            ctx.memory(|m| m.has_focus(id))
        );
        assert!(e.source.contains("for (integer i = 0; i < count; ++i)"), "the text stays");
    }

    #[test]
    fn undoing_a_snippet_expansion_ends_the_fill() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(26),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default\n{\n    state_entry()\n    {\n        f".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("snippet_undo_test");
        let end = e.source.chars().count();
        editing::select(&ctx, id, end..end, true);
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        frame(e, vec![], 0.0);
        frame(e, vec![egui::Event::Text("o".into())], 0.1);
        frame(e, vec![key(egui::Key::Enter)], 0.2);
        assert!(e.tools.snippet.is_some(), "the fill is active");
        let undo = egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(e, vec![undo.clone()], 0.3);
        frame(e, vec![undo], 0.35);
        assert!(
            e.tools.snippet.is_none(),
            "undoing the expansion ends the fill: snippet={} source={:?}",
            e.tools.snippet.is_some(),
            e.source
        );
        assert!(!e.source.contains("for (integer"), "the expansion is gone: {}", e.source);
    }

    #[test]
    fn menu_undo_ends_the_fill() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(27),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default\n{\n    state_entry()\n    {\n        f".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("menu_undo_snippet_test");
        let end = e.source.chars().count();
        editing::select(&ctx, id, end..end, true);
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        frame(e, vec![], 0.0);
        frame(e, vec![egui::Event::Text("o".into())], 0.1);
        frame(e, vec![key(egui::Key::Enter)], 0.2);
        assert!(e.tools.snippet.is_some(), "the fill is active");
        frame(e, vec![], 0.25);
        // The menu posts its command inside the frame, as the menus do.
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                time: Some(0.3),
                focused: true,
                ..Default::default()
            },
            |ui| {
                ui.ctx().data_mut(|d| d.insert_temp(Id::unique((id, "command")), Command::Undo));
                run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions);
                dialogs(ui.ctx(), &p, e, id, &mut settings, &mut prefs, &mut actions);
            },
        );
        output.textures_delta.clear();
        assert!(e.tools.snippet.is_none(), "menu Undo ends the fill: source={:?}", e.source);
    }

    #[test]
    fn ctrl_space_opens_completion_without_typing_and_reopens_after_escape() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(14),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(
            request,
            target,
            Ok("default\n{\n    state_entry()\n    {\n        llSay(0, \"hi\");\n    }\n}\n".into()),
        );
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("ctrl_space_test");
        let at = e.source.find("llSay").expect("the call");
        let mut placed = false;
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            if !placed {
                placed = true;
                editing::select(&ctx, id, at..at, true);
            }
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let ctrl_space = || egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        };
        frame(e, vec![], 0.0);
        frame(e, vec![], 0.1);
        assert!(e.tools.popup.is_none(), "nothing opens on its own");
        frame(e, vec![ctrl_space()], 0.2);
        assert!(e.tools.popup.is_some(), "Ctrl+Space opens with no letters typed");
        frame(e, vec![key(egui::Key::Escape)], 0.3);
        assert!(e.tools.popup.is_none(), "Escape dismisses it");
        frame(e, vec![ctrl_space()], 0.4);
        assert!(e.tools.popup.is_some(), "Ctrl+Space reopens the same word");
        frame(e, vec![key(egui::Key::Escape)], 0.5);
        // a native macOS Command+Space event carries both flags
        let command_space = egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                mac_cmd: true,
                command: true,
                ..egui::Modifiers::NONE
            },
        };
        let caret_at = editing::cursor(&ctx, id).primary.index.0;
        frame(e, vec![key(egui::Key::Space), egui::Event::Text(" ".into())], 0.55);
        assert!(e.tools.popup.is_none(), "a plain Space opens nothing");
        assert_eq!(e.source.chars().nth(caret_at), Some(' '), "and the space is typed");
        frame(e, vec![command_space], 0.6);
        assert!(e.tools.popup.is_some(), "Command+Space opens it too (macOS)");
    }

    #[test]
    fn directives_complete_inside_a_directive_line_when_the_preprocessor_is_on() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(28),
        };
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("#in".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings {
            preprocessor: true,
            ..Default::default()
        };
        let mut prefs = Panels::default();
        let id = Id::unique("directive_completion_test");
        let end = e.source.chars().count();
        editing::select(&ctx, id, end..end, true);
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        frame(e, vec![], 0.0);
        frame(e, vec![egui::Event::Text("c".into())], 0.1);
        let popup = e.tools.popup.as_ref().expect("the directive list opens");
        assert!(
            popup.items.iter().any(|c| c.name == "include"),
            "include is offered: {:?}",
            popup.items.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()
        );
        frame(e, vec![key(egui::Key::Enter)], 0.2);
        assert!(e.source.starts_with("#include"), "accepting completes the directive: {}", e.source);
    }

    #[test]
    fn hover_on_own_variable_shows_its_declaration() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(15),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(
            request,
            target,
            Ok("integer total = 0;\ndefault\n{\n    state_entry()\n    {\n        llSay(0, (string)total);\n    }\n}\n".into()),
        );
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("hover_decl_test");
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    predicted_dt: 0.1,
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let mut output = frame(e, vec![], 0.0);
        for step in 1..3 {
            output = frame(e, vec![], step as f64 * 0.1);
        }
        // Rest the pointer mid-"total" on its use, as a reader would.
        let pointer = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.contains("(string)total") => {
                    let at = t.galley.job.text.find("(string)total").expect("the use") + "(string)".len() + 2;
                    Some(
                        t.galley
                            .pos_from_cursor(egui::text::CCursor::new(at))
                            .translate(t.pos.to_vec2())
                            .center(),
                    )
                }
                _ => None,
            })
            .expect("the use is painted");
        output = frame(e, vec![egui::Event::PointerMoved(pointer)], 0.3);
        std::thread::sleep(std::time::Duration::from_millis(600));
        for step in 4..=12 {
            output = frame(e, vec![egui::Event::PointerMoved(pointer)], step as f64 * 0.1);
        }
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text.starts_with("integer total"))),
            "the popover shows the variable's own declaration"
        );
    }

    #[test]
    fn ctrl_click_jumps_to_the_declaration_and_plain_places_otherwise() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(16),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(
            request,
            target,
            Ok("integer total = 0;\ndefault\n{\n    state_entry()\n    {\n        llSay(0, (string)total);\n    }\n}\n".into()),
        );
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("ctrl_click_test");
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    predicted_dt: 0.1,
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let word_pos = |output: &egui::FullOutput, needle: &str, skip: usize| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text.contains(needle) => {
                        let at = t.galley.job.text.find(needle).expect("painted") + skip;
                        Some(
                            t.galley
                                .pos_from_cursor(egui::text::CCursor::new(at))
                                .translate(t.pos.to_vec2())
                                .center(),
                        )
                    }
                    _ => None,
                })
                .expect("the word is painted")
        };
        let ctrl_click = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::CTRL,
        };
        let mut output = frame(e, vec![], 0.0);
        for step in 1..3 {
            output = frame(e, vec![], step as f64 * 0.1);
        }
        // Ctrl+click on the use of `total` lands on its declaration.
        let usage = word_pos(&output, "(string)total", "(string)".len() + 2);
        frame(e, vec![egui::Event::PointerMoved(usage), ctrl_click(usage, true)], 0.3);
        frame(e, vec![ctrl_click(usage, false)], 0.4);
        frame(e, vec![], 0.5);
        assert_eq!(
            editing::cursor(&ctx, id).primary.index.0,
            "integer ".len(),
            "the caret jumped to the declared name"
        );
        // Ctrl+click on a catalogue-only name just places the caret there.
        let say = word_pos(&output, "llSay", 2);
        frame(e, vec![egui::Event::PointerMoved(say), ctrl_click(say, true)], 0.6);
        frame(e, vec![ctrl_click(say, false)], 0.7);
        frame(e, vec![], 0.8);
        let caret = editing::cursor(&ctx, id).primary.index.0;
        let say_at = e.source.find("llSay").expect("the call");
        assert!(
            (say_at..=say_at + 5).contains(&caret),
            "a normal click placement on llSay, got {caret}"
        );
    }

    #[test]
    fn help_menu_item_opens_the_shortcuts_dialog() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(17),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default {}\n".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("shortcuts_dialog_test");
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    predicted_dt: 0.1,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions);
                    dialogs(ui.ctx(), &p, e, id, &mut settings, &mut prefs, &mut actions);
                },
            );
            output.textures_delta.clear();
            output
        };
        let text_center = |output: &egui::FullOutput, needle: &str| {
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.contains(needle) => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
                _ => None,
            })
        };
        let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut output = frame(e, vec![], 0.0);
        for step in 1..3 {
            output = frame(e, vec![], step as f64 * 0.1);
        }
        let help = text_center(&output, aurora_i18n::tr!("script-menu-help")).expect("the Help menu");
        frame(e, vec![egui::Event::PointerMoved(help), press(help, true)], 0.3);
        frame(e, vec![press(help, false)], 0.4);
        output = frame(e, vec![], 0.45);
        let item = text_center(&output, aurora_i18n::tr!("script-shortcuts-title")).expect("the shortcuts item");
        frame(e, vec![egui::Event::PointerMoved(item), press(item, true)], 0.5);
        output = frame(e, vec![press(item, false)], 0.6);
        assert!(e.tools.shortcuts.open, "the dialog opened");
        assert!(
            output.shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text.contains(aurora_i18n::tr!("script-shortcuts-title")))
            ),
            "the dialog is titled"
        );
        output = frame(e, vec![], 0.7);
        assert!(
            output.shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text.contains(aurora_i18n::tr!("script-shortcuts-accept")))
            ),
            "the dialog lists the completion rows"
        );
    }

    #[test]
    fn job_backgrounds_back_the_line_occurrences_and_brackets_behind_the_glyphs() {
        let p = crate::theme::Theme::default().palette();
        let settings = ScriptSettings::default();
        let format = egui::TextFormat::simple(egui::FontId::monospace(13.0), egui::Color32::WHITE);
        let backgrounds = |job: &egui::text::LayoutJob| {
            job.sections
                .iter()
                .map(|s| (s.byte_range.start.0..s.byte_range.end.0, s.format.background))
                .collect::<Vec<_>>()
        };
        // the caret's line is backed, and the other occurrence stronger
        let source = "count count";
        let mut job = egui::text::LayoutJob::default();
        job.append(source, 0.0, format.clone());
        paint_job_backgrounds(&mut job, source, 1, false, &settings, &p, None, None);
        let backed = backgrounds(&job);
        assert_eq!(
            backed,
            vec![(0..6, p.raised.gamma_multiply(0.13)), (6..11, p.raised.gamma_multiply(0.30))],
            "the caret's line is backed, its other occurrence stronger"
        );
        // brackets outrank both
        let source = "(count) count";
        let mut job = egui::text::LayoutJob::default();
        job.append(source, 0.0, format);
        let bracket = editing::bracket_match(source, 1, false).expect("bracket pair");
        paint_job_backgrounds(&mut job, source, 1, false, &settings, &p, Some(&bracket), None);
        let backed = backgrounds(&job);
        assert!(backed.contains(&(0..1, p.raised.gamma_multiply(0.55))));
        assert!(backed.contains(&(6..7, p.raised.gamma_multiply(0.55))));
        // a section already carrying a background (a search mark) keeps it
        let source = "count count";
        let mut job = egui::text::LayoutJob::default();
        let mut marked = egui::TextFormat::simple(egui::FontId::monospace(13.0), egui::Color32::WHITE);
        marked.background = p.amber;
        job.append(source, 0.0, marked);
        paint_job_backgrounds(&mut job, source, 1, false, &settings, &p, None, None);
        let backed = backgrounds(&job);
        assert!(
            backed.iter().all(|(_, bg)| *bg == p.amber),
            "search marks survive the aids: {backed:?}"
        );
    }

    #[test]
    fn status_bar_zoom_and_toggles_write_the_shared_settings() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(13),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        assert!(
            crate::ui::icons::global("app-window-filled").is_some(),
            "the single window glyph loads"
        );
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default {}\n".into()));
        let e = &mut editors.documents[0];
        let mut settings = ScriptSettings::default();
        fn run_bar(
            ctx: &egui::Context,
            p: &Palette,
            e: &mut Editor,
            settings: &mut ScriptSettings,
            events: Vec<egui::Event>,
        ) -> (Vec<egui::epaint::ClippedShape>, Vec<Action>) {
            let mut actions = Vec::new();
            let mut console_open = false;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 200.0))),
                    events,
                    ..Default::default()
                },
                |ui| status_bar(ui, p, e, Id::unique("status_test"), settings, &mut actions, &mut console_open),
            );
            let shapes = std::mem::take(&mut output.shapes);
            output.textures_delta.clear();
            (shapes, actions)
        }
        let click = |ctx: &egui::Context, p: &Palette, e: &mut Editor, settings: &mut ScriptSettings, pos: egui::Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run_bar(ctx, p, e, settings, vec![egui::Event::PointerMoved(pos), press(true)]);
            run_bar(ctx, p, e, settings, vec![press(false)])
        };
        e.running = Some(true);
        let (shapes, _) = run_bar(&ctx, &p, e, &mut settings, Vec::new());
        // the five 20pt button faces, left to right: single window
        // mode, minus, plus, wrap, minimap (the last two far right,
        // right of the running state)
        let mut buttons: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(rect) if rect.rect.width() == 20.0 && rect.rect.height() == 20.0 => Some(rect.rect),
                _ => None,
            })
            .collect();
        buttons.sort_by(|a, b| a.left().total_cmp(&b.left()));
        assert!(buttons.len() >= 5, "zoom and toggle buttons painted: {buttons:?}");
        let single_window = buttons[0].center();
        let minus = buttons[1].center();
        let plus = buttons[2].center();
        let zoom_box = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(rect) if rect.rect.width() == 44.0 && rect.rect.height() == 20.0 => Some(rect.rect),
                _ => None,
            })
            .expect("the zoom number has its fixed slot");
        assert!(
            (zoom_box.center().y - minus.y).abs() < 0.6,
            "the zoom number centres on the steppers: {} vs {minus:?}",
            zoom_box.center().y
        );
        let wrap_icon = buttons[3].center();
        let minimap_icon = buttons[4].center();
        // The runtime picker stands left of the running word, and the
        // two toggles right of both, at the far end.
        let word_x = |text: &str| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == text => Some(t.pos.x + t.galley.size().x / 2.0),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing bar word {text:?}"))
        };
        let runtime_x = word_x(aurora_i18n::tr!("script-target-mono"));
        let running_x = word_x(aurora_i18n::tr!("script-state-running"));
        assert!(runtime_x < running_x, "runtime {runtime_x} left of running {running_x}");
        assert!(
            wrap_icon.x > running_x && minimap_icon.x > wrap_icon.x,
            "toggles far right: {wrap_icon:?} {minimap_icon:?}"
        );
        let drag_center = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.starts_with("13") => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
                _ => None,
            })
            .expect("the zoom number is painted");
        assert_eq!(settings.font_size, 13.0);
        // buttons left to right: single window, minus, plus, wrap, minimap
        click(&ctx, &p, e, &mut settings, plus);
        assert_eq!(settings.font_size, 14.0, "plus steps by one point");
        click(&ctx, &p, e, &mut settings, minus);
        assert_eq!(settings.font_size, 13.0, "minus steps back");
        settings.font_size = 8.0;
        click(&ctx, &p, e, &mut settings, minus);
        assert_eq!(settings.font_size, 8.0, "the zoom clamps at 8");
        // dragging the number writes whole points inside the range
        run_bar(&ctx, &p, e, &mut settings, vec![egui::Event::PointerMoved(drag_center)]);
        run_bar(
            &ctx,
            &p,
            e,
            &mut settings,
            vec![egui::Event::PointerButton {
                pos: drag_center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let (_, move_actions) = run_bar(
            &ctx,
            &p,
            e,
            &mut settings,
            vec![egui::Event::PointerMoved(drag_center + Vec2::new(60.0, 0.0))],
        );
        assert!(
            !move_actions.iter().any(|a| matches!(a, Action::SettingsChanged)),
            "a drag does not persist mid-move"
        );
        let (_, release_actions) = run_bar(
            &ctx,
            &p,
            e,
            &mut settings,
            vec![egui::Event::PointerButton {
                pos: drag_center + Vec2::new(60.0, 0.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            release_actions.iter().any(|a| matches!(a, Action::SettingsChanged)),
            "the release frame persists the dragged zoom"
        );
        assert!(
            (9.0..=32.0).contains(&settings.font_size) && settings.font_size.fract() == 0.0,
            "dragged to a whole-point size in range: {}",
            settings.font_size
        );
        let (_, actions) = click(&ctx, &p, e, &mut settings, wrap_icon);
        assert!(!settings.word_wrap, "the wrap toggle flips the shared setting");
        assert!(actions.iter().any(|a| matches!(a, Action::SettingsChanged)));
        let _ = click(&ctx, &p, e, &mut settings, minimap_icon);
        assert!(!settings.minimap, "the minimap toggle flips the shared setting");
        let (_, actions) = click(&ctx, &p, e, &mut settings, single_window);
        assert!(!settings.single_window, "the far-left toggle flips single window mode");
        assert!(actions.iter().any(|a| matches!(a, Action::SettingsChanged)));
    }

    #[test]
    fn wrapped_caret_row_range_and_literal_tab_stops_follow_the_setting() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut first = ctx.run_ui(egui::RawInput::default(), |_| {});
        first.textures_delta.clear();
        let font = egui::FontId::monospace(13.0);
        // a long logical line wrapped over several rows: the range is the
        // caret's visual row, not the whole line
        let long = "word ".repeat(30).trim_end().to_owned();
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = 80.0;
        job.append(&long, 0.0, egui::TextFormat::simple(font.clone(), egui::Color32::WHITE));
        let galley = ctx.fonts_mut(|f| f.layout_job(job));
        assert!(galley.rows.len() > 1, "wrapped: {}", galley.rows.len());
        let caret = long.len() / 2;
        let range = caret_row_range(&galley, &long, caret).expect("the caret row of a wrapped line");
        let start_char = long[..range.start].chars().count();
        let end_char = long[..range.end].chars().count();
        assert!(
            start_char <= caret && caret <= end_char,
            "caret {caret} in {range:?} ({start_char}..{end_char})"
        );
        assert!(range.end - range.start < long.len(), "one visual row only");
        // a single-row line needs no restriction
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = 800.0;
        job.append("short line", 0.0, egui::TextFormat::simple(font.clone(), egui::Color32::WHITE));
        let galley = ctx.fonts_mut(|f| f.layout_job(job));
        assert!(caret_row_range(&galley, "short line", 3).is_none());

        // literal tabs in the laid-out source advance to the next stop of
        // the setting, at widths 8 and 2
        for (tab_size, columns) in [(8i32, 8.0f32), (2, 2.0)] {
            use aurora_net::scripts::ScriptTarget;
            use uuid::Uuid;
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let _icons = crate::ui::icons::Icons::load(&ctx, None);
            let target = ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(30 + tab_size as u128),
            };
            let mut editors = super::super::Editors::default();
            let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
            editors.loaded(request, target, Ok("a\tb".into()));
            let e = &mut editors.documents[0];
            e.tools.focus_start = false;
            let mut settings = ScriptSettings {
                tab_size,
                ..Default::default()
            };
            let mut prefs = Panels::default();
            let id = Id::unique(format!("tab_stops_test_{tab_size}"));
            editing::select(&ctx, id, 2..2, true);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    time: Some(0.0),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut Vec::new()),
            );
            output.textures_delta.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    time: Some(0.1),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut Vec::new()),
            );
            output.textures_delta.clear();
            let space = ctx.fonts_mut(|f| f.layout_no_wrap(" ".to_owned(), font.clone(), egui::Color32::PLACEHOLDER).size().x);
            let source_galley = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text.starts_with("a\tb") => Some(t.galley.clone()),
                    _ => None,
                })
                .expect("the source is painted");
            let b_x = source_galley.pos_from_cursor(egui::text::CCursor::new(2)).min.x;
            assert!(
                (b_x - columns * space).abs() < 1.5,
                "tab width {tab_size}: b at {b_x}, wanted {} ({} spaces)",
                columns * space,
                columns
            );
        }
    }

    #[test]
    fn ctrl_space_accepts_at_zero_and_one_letters_with_enter_tab_and_click() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        // zero letters, Enter
        {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let _icons = crate::ui::icons::Icons::load(&ctx, None);
            let target = ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(21),
            };
            let mut editors = super::super::Editors::default();
            let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
            editors.loaded(
                request,
                target,
                Ok("default\n{\n    state_entry()\n    {\n        llSay(0, \"hi\");\n    }\n}\n".into()),
            );
            let e = &mut editors.documents[0];
            e.tools.focus_start = false;
            let mut settings = ScriptSettings::default();
            let mut prefs = Panels::default();
            let id = Id::unique("ctrl_space_accept_zero");
            let at = e.source.find("llSay").expect("the call");
            let mut placed = false;
            let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
                if !placed {
                    placed = true;
                    editing::select(&ctx, id, at..at, true);
                }
                let mut actions = Vec::new();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                        events,
                        time: Some(time),
                        focused: true,
                        ..Default::default()
                    },
                    |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
                );
                output.textures_delta.clear();
                output
            };
            let ctrl_space = egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            };
            frame(e, vec![], 0.0);
            frame(e, vec![], 0.1);
            frame(e, vec![ctrl_space.clone()], 0.2);
            let chosen = e.tools.popup.as_ref().and_then(|popup| popup.current()).cloned().expect("the list");
            frame(e, vec![key(egui::Key::Enter)], 0.3);
            assert!(e.tools.popup.is_none(), "accepting closes the list");
            if chosen.kind == super::super::completion::Kind::Snippet {
                assert!(e.tools.snippet.is_some(), "the snippet fill began: {}", e.source);
            } else {
                assert!(e.source.contains(&chosen.name), "the name landed: {}", e.source);
            }
        }
        // one letter, Tab
        {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let _icons = crate::ui::icons::Icons::load(&ctx, None);
            let target = ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(22),
            };
            let mut editors = super::super::Editors::default();
            let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
            editors.loaded(request, target, Ok("default\n{\n    state_entry()\n    {\n        l".into()));
            let e = &mut editors.documents[0];
            e.tools.focus_start = false;
            let mut settings = ScriptSettings::default();
            let mut prefs = Panels::default();
            let id = Id::unique("ctrl_space_accept_one");
            let end = e.source.chars().count();
            let mut placed = false;
            let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
                if !placed {
                    placed = true;
                    editing::select(&ctx, id, end..end, true);
                }
                let mut actions = Vec::new();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                        events,
                        time: Some(time),
                        focused: true,
                        ..Default::default()
                    },
                    |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
                );
                output.textures_delta.clear();
                output
            };
            let ctrl_space = egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            };
            frame(e, vec![], 0.0);
            frame(e, vec![], 0.1);
            frame(e, vec![ctrl_space], 0.2);
            let chosen = e
                .tools
                .popup
                .as_ref()
                .and_then(|popup| popup.current())
                .cloned()
                .expect("the list at one letter");
            frame(e, vec![key(egui::Key::Tab)], 0.3);
            assert!(e.tools.popup.is_none(), "Tab accepting closes the list");
            assert!(e.source.contains(&chosen.name), "Tab inserted {}: {}", chosen.name, e.source);
        }
        // zero letters, click on the first row
        {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let _icons = crate::ui::icons::Icons::load(&ctx, None);
            let target = ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(23),
            };
            let mut editors = super::super::Editors::default();
            let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
            editors.loaded(
                request,
                target,
                Ok("default\n{\n    state_entry()\n    {\n        llSay(0, \"hi\");\n    }\n}\n".into()),
            );
            let e = &mut editors.documents[0];
            e.tools.focus_start = false;
            let mut settings = ScriptSettings::default();
            let mut prefs = Panels::default();
            let id = Id::unique("ctrl_space_accept_click");
            let at = e.source.find("llSay").expect("the call");
            let mut placed = false;
            let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
                if !placed {
                    placed = true;
                    editing::select(&ctx, id, at..at, true);
                }
                let mut actions = Vec::new();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                        events,
                        time: Some(time),
                        focused: true,
                        ..Default::default()
                    },
                    |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
                );
                output.textures_delta.clear();
                output
            };
            let ctrl_space = egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            };
            frame(e, vec![], 0.0);
            frame(e, vec![], 0.1);
            let out = frame(e, vec![ctrl_space], 0.2);
            let chosen = e.tools.popup.as_ref().and_then(|popup| popup.current()).cloned().expect("the list");
            let row = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.job.text == chosen.name => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("the first row {} is painted", chosen.name));
            let press = |pressed: bool| egui::Event::PointerButton {
                pos: row,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(e, vec![egui::Event::PointerMoved(row), press(true)], 0.3);
            frame(e, vec![press(false)], 0.4);
            assert!(e.tools.popup.is_none(), "clicking a row accepts and closes");
            if chosen.kind == super::super::completion::Kind::Snippet {
                assert!(e.tools.snippet.is_some(), "the clicked snippet began: {}", e.source);
            } else {
                assert!(e.source.contains(&chosen.name), "the clicked name landed: {}", e.source);
            }
        }
    }

    #[test]
    fn popup_and_snippet_share_escape_and_shift_tab_goes_to_the_snippet() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(24),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default\n{\n    state_entry()\n    {\n        f".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("popup_snippet_escape_test");
        let end = e.source.chars().count();
        editing::select(&ctx, id, end..end, true);
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let ctrl_space = egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        };
        let shift_tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };
        frame(e, vec![], 0.0);
        frame(e, vec![egui::Event::Text("o".into())], 0.1);
        frame(e, vec![key(egui::Key::Enter)], 0.2);
        assert!(e.tools.snippet.is_some(), "the fill is active");
        // Tab to the empty body placeholder, where Ctrl+Space has
        // candidates to offer (at `count` there are none)
        frame(e, vec![key(egui::Key::Tab)], 0.3);
        frame(e, vec![ctrl_space], 0.4);
        assert!(e.tools.popup.is_some(), "the list opens over the fill");
        let before_shift_tab = e.source.clone();
        frame(e, vec![shift_tab], 0.5);
        assert!(e.tools.snippet.is_some(), "Shift+Tab stays with the snippet");
        assert_eq!(
            e.source, before_shift_tab,
            "Shift+Tab is not the list's plain Tab (nothing accepted)"
        );
        frame(e, vec![key(egui::Key::Escape)], 0.6);
        assert!(e.tools.popup.is_none(), "one Escape closes the list");
        assert!(e.tools.snippet.is_none(), "and the fill with it");
    }

    #[test]
    fn paste_and_undo_do_not_open_completion() {
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;

        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(25),
        };
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut editors = super::super::Editors::default();
        let request = editors.open(target, "Script".into(), true, true, 0).expect("load");
        editors.loaded(request, target, Ok("default\n{\n    state_entry()\n    {\n        llSa".into()));
        let e = &mut editors.documents[0];
        e.tools.focus_start = false;
        let mut settings = ScriptSettings::default();
        let mut prefs = Panels::default();
        let id = Id::unique("paste_undo_completion_test");
        let end = e.source.chars().count();
        editing::select(&ctx, id, end..end, true);
        let mut frame = |e: &mut Editor, events: Vec<egui::Event>, time: f64| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    time: Some(time),
                    focused: true,
                    ..Default::default()
                },
                |ui| run_body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        let undo = egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(e, vec![], 0.0);
        frame(e, vec![], 0.1);
        frame(e, vec![egui::Event::Paste("y".into())], 0.2);
        assert!(e.source.ends_with("llSay"), "the paste landed: {}", e.source);
        assert!(e.tools.popup.is_none(), "a paste opens nothing");
        frame(e, vec![egui::Event::Text("x".into())], 0.3);
        assert!(e.source.ends_with("llSayx"), "typing landed");
        frame(e, vec![undo.clone()], 0.4);
        assert!(e.source.ends_with("llSa"), "undo took the edits back: {}", e.source);
        assert!(e.tools.popup.is_none(), "undo reopens nothing");
    }
}
