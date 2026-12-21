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
        widgets::{Floater, flat_button, icon_button_sized, overlay, overlay_opaque},
    },
};
use egui::{Id, RichText, Vec2};

/// Height of the editor's toolbar row: menus, icon buttons, the
/// experience picker and Save all stand this tall.
const TOOLBAR_BUTTON: f32 = 24.0;

#[derive(Default)]
pub(super) struct Tools {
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
    #[cfg(test)]
    pub(super) overview_rect: Option<egui::Rect>,
    minimap_cache: Option<(String, bool, u64, usize, Vec<(Option<(usize, usize)>, ColorRole)>)>,
    /// The open completion list, its per-word dismissal, and the source
    /// and caret of the last frame: an edit is what opens the list.
    pub popup: Option<super::completion::Popup>,
    popup_dismissed: Option<(usize, String)>,
    popup_scroll: bool,
    prev_source: String,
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
    /// Lexed/scanned snapshot of one source text, shared by brackets,
    /// candidates and hover; rebuilt only when its key changes.
    doc_cache: Option<(String, bool, u64, super::completion::Document)>,
    doc_gen: u64,
    hover_decl: Option<(u64, std::ops::Range<usize>, Option<super::completion::Declaration>)>,
    pub revert: bool,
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
    footer_height: f32,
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
            super::completion::Document::build(source, lua, reference::all(lua)),
        ));
        *generation_count += 1;
        *hover_decl = None;
    }
    &cache.as_ref().expect("just stored").3
}

impl Tools {
    fn document(&mut self, source: &str, lua: bool) -> &super::completion::Document {
        cached_document(&mut self.doc_cache, &mut self.doc_gen, &mut self.hover_decl, source, lua)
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
fn clear_transient(e: &mut Editor) {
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
            e.loaded = false;
            e.say(aurora_i18n::tr!("common-loading-2"));
            actions.push(Action::Reload { request, target: e.target });
        }
        Command::Revert => e.tools.revert = true,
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
                .sync(if e.tools.processed { &e.tools.processed_source } else { &e.source });
            e.folding.collapse_all();
            editing::select(ctx, id, 0..0, false);
        }
        Command::ExpandAll => e.folding.expand_all(),
    }
}

pub(super) fn body(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &mut Editor,
    id: Id,
    settings: &mut ScriptSettings,
    prefs: &mut Panels,
    actions: &mut Vec<Action>,
) {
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
    // Measure the actual controls: the tabs and diagnostics.
    // Repaint after a width/status change, without replaying
    // asynchronous actions.
    let footer_height = if e.tools.footer_height > 0.0 {
        e.tools.footer_height
    } else {
        155.0
    };
    let height = (ui.available_height() - footer_height - ui.spacing().item_spacing.y - 8.0).max(120.0);
    source(ui, p, e, id, settings, height, &prefs.search);
    // Over the source's top, below the toolbar: painting it last over the
    // source frame leaves its layout, scroll and caret where they were.
    top_strip(ui, p, e, id, actions);
    // The tabs ride under the source, over the footer: they stay in the
    // measured room so the source never slides under them.
    let footer = ui.scope(|ui| {
        tabs_row(ui, p, e, settings);
        footer(ui, p, e, id, settings, actions)
    });
    if (e.tools.footer_height - footer.response.rect.height()).abs() > 0.5 {
        e.tools.footer_height = footer.response.rect.height();
        ctx.request_repaint();
    }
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
            if icon_button_sized(ui, p, icon, label, enabled(command, e, &ctx, id), TOOLBAR_BUTTON) {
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
    let ink = p.ink.gamma_multiply(fade);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, ink);
    let width = SIDE + ICON + GAP + galley.size().x + SIDE;
    // the toolbar height, unless enlarged text needs more room (the
    // experience picker's measure)
    let height = (galley.size().y + 8.0).max(TOOLBAR_BUTTON);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, height),
        if clickable { egui::Sense::click() } else { egui::Sense::hover() },
    );
    let fill = if clickable && response.hovered() {
        p.raised.lerp_to_gamma(p.ink, 0.16)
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
        if e.target.object.is_nil() {
            return;
        }
        let resettable = e.can_reset && e.saving.is_none();
        if icon_button_sized(ui, p, "reload", aurora_i18n::tr!("script-reset"), resettable, TOOLBAR_BUTTON) && resettable {
            actions.push(Action::Reset(e.target));
        }
        let pausing = e.running.unwrap_or(false);
        let switchable = e.can_edit && e.running.is_some() && e.saving.is_none();
        if icon_button_sized(
            ui,
            p,
            if pausing { "player-pause-filled" } else { "player-play-filled" },
            if pausing {
                aurora_i18n::tr!("script-pause")
            } else {
                aurora_i18n::tr!("script-resume")
            },
            switchable,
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

/// The row under the source: where the preprocessor is in play, the
/// Source/Preprocessed tabs floated right. Status words ride over the
/// source instead (see `top_strip`), so they never appear here too.
/// One small size for the whole row, like the status bar below it.
fn tabs_row(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, settings: &ScriptSettings) {
    let tabs = settings.preprocessor || e.tools.has_processed || e.tools.processed;
    if !tabs {
        e.tools.processed = false;
        return;
    }
    // Inset from the window's edges like the status bar below, so the
    // row never runs past the source sink above it.
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            // Right to left, so Source stays left of Preprocessed.
            ui.spacing_mut().interact_size.y = 18.0;
            for (value, label) in [
                (true, aurora_i18n::tr!("script-tab-processed")),
                (false, aurora_i18n::tr!("script-tab-source")),
            ] {
                let color = if e.tools.processed == value {
                    p.ink
                } else {
                    p.ink.gamma_multiply(0.6)
                };
                if ui
                    .add(egui::Button::new(egui::RichText::new(label).small().color(color)).frame(false))
                    .clicked()
                {
                    e.tools.processed = value;
                }
            }
        });
    });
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

/// The place line under a diagnostic's message: muted, with a jump cue,
/// aligned with the message. True when clicked.
fn strip_place_row(ui: &mut egui::Ui, p: &Palette, error: &str, place: &str) -> bool {
    let mut clicked = false;
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), 18.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::hover());
            if ui
                .add(egui::Label::new(RichText::new(place).small().color(p.muted)).sense(egui::Sense::click()))
                .on_hover_text(error.to_string())
                .clicked()
            {
                clicked = true;
            }
            crate::ui::widgets::glyph(ui, "chevron-right", p.muted, 11.0);
        },
    );
    clicked
}

/// One diagnostic of the strip, aligned under the summary text (the
/// danger triangle there is the only one): the readable message in the
/// ordinary foreground on its own line, its place muted with a jump cue
/// on the line below it (`with_place`), the whole original line on hover.
/// A diagnostic that cannot jump only hovers, so clicks pass through it
/// to the source below. Returns (clicked, put_away).
fn strip_diag_row(ui: &mut egui::Ui, p: &Palette, error: &str, first: bool, with_place: bool) -> (bool, bool) {
    let mut clicked = false;
    let mut put_away = false;
    let close = |ui: &mut egui::Ui, put_away: &mut bool| {
        if crate::ui::widgets::icon_button_sized(ui, p, "x", aurora_i18n::tr!("script-top-hide"), true, 18.0) {
            *put_away = true;
        }
    };
    match diagnostic_parts(error) {
        Some((message, place)) => {
            // The message gets the whole row width; the place underneath
            // never has to compete with it on a narrow editor.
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
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(&message).small().color(p.ink))
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text(error.to_string())
                                .clicked()
                            {
                                clicked = true;
                            }
                        },
                    );
                    if first {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close(ui, &mut put_away));
                    }
                },
            );
            if with_place && strip_place_row(ui, p, error, &place) {
                clicked = true;
            }
        }
        None => {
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
                            ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::hover());
                            ui.add(
                                egui::Label::new(RichText::new(error).small().monospace().color(p.danger))
                                    .truncate()
                                    .sense(egui::Sense::hover()),
                            )
                            .on_hover_text(error.to_string());
                        },
                    );
                    if first {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close(ui, &mut put_away));
                    }
                },
            );
        }
    }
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
    // On a frame too short for all of that, the diagnostic block (message
    // and opener) is reserved first and condition rows yield to it: the
    // word row always shows, conditions only while the reserve still fits.
    let inset = 6.0;
    if !expanded && !e.errors.is_empty() {
        let reserve_diag = 46.0 + if e.errors.len() > 1 { 24.0 } else { 0.0 };
        let avail = (source_rect.height() - inset * 2.0 - 10.0).max(0.0);
        let mut used = 0.0;
        rows.retain(|(kind, ..)| {
            let h = if *kind == StripRow::Waiting { 28.0 } else { 24.0 } + 4.0;
            if *kind == StripRow::Word || used + h + reserve_diag <= avail {
                used += h;
                true
            } else {
                false
            }
        });
    }
    let main_est: f32 = rows
        .iter()
        .map(|(kind, ..)| if *kind == StripRow::Waiting { 28.0 } else { 24.0 } + 4.0)
        .sum();
    // A located diagnostic takes two lines (message, then its place under
    // it); a locationless one stays a single row, but budget for two.
    let want_diag = if e.errors.is_empty() {
        0.0
    } else if expanded {
        (e.errors.len() as f32 * 42.0).min(168.0) + 4.0
    } else {
        46.0 + if e.errors.len() > 1 { 24.0 } else { 0.0 }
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
                            let (clicked, away) = strip_diag_row(ui, p, error, first, true);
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
            // The opener's height was reserved before the condition rows
            // above (see the panel budgeting); the place line only shows
            // when what is left after it still fits the place row.
            let opener_h = if e.errors.len() > 1 { 24.0 } else { 0.0 };
            let with_place = ui.available_height() >= 42.0 + opener_h;
            let (clicked, away) = strip_diag_row(ui, p, error, first, with_place);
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
        // a Lua error's line counts from 1
        let at = editing::line_cursor(
            if e.tools.processed { &e.tools.processed_source } else { &e.source },
            line.saturating_sub(e.first_line()),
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

/// The zoom unit: steppers around a draggable whole-point number. Every
/// change writes the shared setting, so all editor windows follow.
fn zoom_unit(ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings, actions: &mut Vec<Action>) {
    // The bar runs right to left: plus first lands rightmost, minus last
    // leftmost, so the unit reads minus, number, plus. Tight spacing
    // inside the unit, restored for whatever follows it on the bar.
    let spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 2.0;
    let mut points = (settings.font_size.round() as i32).clamp(8, 32);
    if crate::ui::widgets::icon_button_sized(ui, p, "plus", aurora_i18n::tr!("script-status-larger-text"), points < 32, 20.0) {
        points = super::completion::zoomed(points as f32, 1) as i32;
        settings.font_size = points as f32;
        actions.push(Action::SettingsChanged);
    }
    // A fixed 52x20 slot like the steppers, so the number stays centred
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
                    .min_size(Vec2::new(52.0, 20.0)),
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

/// The strip pinned to the editor's bottom: the caret's place on the left,
/// and on the right the zoom unit, the wrap and minimap toggles, the
/// running state and the runtime picker, in fixed slots.
/// Status words and diagnostics ride over the source (`top_strip`).
fn status_bar(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, settings: &mut ScriptSettings, actions: &mut Vec<Action>) {
    egui::Frame::new()
        .fill(p.bar)
        .stroke(surface_stroke(p))
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .inner_margin(egui::Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.add_space(1.0);
            ui.spacing_mut().interact_size.y = 20.0;
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), (STATUS_BAR - 4.0).max(20.0)),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(aurora_i18n::tr!(
                            "script-position",
                            line = (e.tools.position.0 + e.first_line()) as i64,
                            column = (e.tools.position.1 + e.first_line()) as i64
                        ))
                        .small()
                        .color(p.muted),
                    );
                    // Right to left, so the first widget lands far right:
                    // the runtime picker, then a middot, then whether it
                    // runs with its dot, then the hairlines around the
                    // minimap and wrap toggles and the zoom unit. One size
                    // and one colour for everything the bar says.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(
                            e.can_edit && e.loaded && e.saving.is_none() && (e.target.object.is_nil() || e.running.is_some()),
                            |ui| {
                                compile_target(ui, p, e);
                            },
                        )
                        .response
                        .on_hover_text(aurora_i18n::tr!("script-target-hint"));
                        let state = match e.running {
                            Some(true) => Some((p.success, aurora_i18n::tr!("script-state-running"))),
                            Some(false) => Some((p.muted, aurora_i18n::tr!("script-state-stopped"))),
                            None => None,
                        };
                        if let Some((color, state)) = state {
                            ui.label(RichText::new("·").small().color(p.muted));
                            ui.label(RichText::new(state).small().color(p.muted));
                            crate::ui::widgets::status_dot(ui, color);
                        } else if !e.target.object.is_nil() && e.loaded && e.can_read {
                            // The running state is still unknown: ask again
                            // from here too, so putting the strip over the
                            // source away never strands the save (it needs
                            // the reply) without a way to retry.
                            ui.label(RichText::new("·").small().color(p.muted));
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
                        bar_separator(ui, p);
                        if crate::ui::widgets::icon_toggle_sized(
                            ui,
                            p,
                            "map",
                            aurora_i18n::tr!("script-status-minimap"),
                            settings.minimap,
                            20.0,
                        ) {
                            settings.minimap = !settings.minimap;
                            actions.push(Action::SettingsChanged);
                        }
                        if crate::ui::widgets::icon_toggle_sized(
                            ui,
                            p,
                            "arrow-autofit-width-filled",
                            aurora_i18n::tr!("script-preferences-word-wrap"),
                            settings.word_wrap,
                            20.0,
                        ) {
                            settings.word_wrap = !settings.word_wrap;
                            actions.push(Action::SettingsChanged);
                        }
                        bar_separator(ui, p);
                        zoom_unit(ui, p, settings, actions);
                    });
                },
            );
        });
}

fn footer(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, _id: Id, settings: &mut ScriptSettings, actions: &mut Vec<Action>) {
    // Every word — status, conditions and diagnostics — rides over the
    // source now (`top_strip`); only the status bar stays down here.
    status_bar(ui, p, e, settings, actions);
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

fn source(ui: &mut egui::Ui, p: &Palette, e: &mut Editor, id: Id, settings: &ScriptSettings, height: f32, search: &Search) {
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
        .sync(if e.tools.processed { &e.tools.processed_source } else { &e.source });
    e.folding.reveal(editing::cursor(ui.ctx(), id).primary);
    // The same sink as the Build Contents list: the same fill, window
    // radius and inset.
    let framed = egui::Frame::new()
        .fill(settings.color(ColorRole::Background, p))
        .stroke(surface_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(3.0)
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
                ui.horizontal_top(|ui| {
                    let map_width = if settings.minimap && ui.available_width() > 180.0 {
                        f32::from(settings.minimap_width.clamp(40, 100))
                    } else {
                        0.0
                    };
                    let spacing = if map_width > 0.0 { ui.spacing().item_spacing.x } else { 0.0 };
                    let editor_width = (ui.available_width() - map_width - spacing).max(1.0);
                    #[cfg(test)]
                    {
                        e.tools.overview_rect = None;
                    }
                    let mut galley = None;
                    let mut scroll = crate::ui::scroll_area::ScrollArea::new([!settings.word_wrap, true]);
                    if settings.word_wrap {
                        scroll = scroll.horizontal_scroll_offset(0.0);
                    }
                    let scroll_output = ui
                        .allocate_ui_with_layout(Vec2::new(editor_width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                            scroll
                                .id_salt((id, "source"))
                                .auto_shrink([false, false])
                                .max_height(height)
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
                                                if e.tools.document(&source, lua).typed_word_min(&source, caret, lua, 0, settings.preprocessor).is_some() {
                                                    super::focus::claim_completion(&ctx, id);
                                                } else {
                                                    super::focus::release_completion(&ctx, id);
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
                                            let aids_on = e.loaded && !ui.is_sizing_pass();
                                            let mut build_job = |source_text: &str| {
                                                let mut job = e.highlighter.custom(
                                                    source_text,
                                                    p,
                                                    font.clone(),
                                                    settings,
                                                    &query,
                                                    insensitive,
                                                    whole_words,
                                                    lua,
                                                );
                                                // panel_script_ed.xml enables wrapping; only the visual rows change.
                                                job.wrap.max_width = if settings.word_wrap { wrap } else { f32::INFINITY };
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
                                                        e.tools
                                                            .pill_cache
                                                            .resolve(
                                                                source_text,
                                                                lua,
                                                                &font,
                                                                crate::lsl_keywords::generation(),
                                                                ctx.pixels_per_point().to_bits(),
                                                                ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT),
                                                                Some(crate::ui::fonts::installed_at(ctx).unwrap_or(0).max(crate::ui::fonts::editor_generation_frame(ctx))),
                                                                &mut measure,
                                                            )
                                                            .iter()
                                                            .map(|tag| (tag.at, tag.room))
                                                            .collect()
                                                    };
                                                    super::arg_pills::reserve_room(&mut job, &marks);
                                                }
                                                e.folding.sync(source_text);
                                                e.folding.layout(&mut job);
                                                split_tab_stops(&mut job, source_text, settings.tab_width());
                                                let bracket = if aids_on && settings.highlight_bracket {
                                                    let caret = editing::cursor(ui.ctx(), id).primary.index.0;
                                                    let tokens = &cached_document(
                                                        &mut e.tools.doc_cache,
                                                        &mut e.tools.doc_gen,
                                                        &mut e.tools.hover_decl,
                                                        source_text,
                                                        lua,
                                                    )
                                                    .tokens;
                                                    editing::bracket_match_tokens(source_text, caret, tokens).or_else(|| {
                                                        lua.then(|| editing::lua_block_match_tokens(source_text, caret, tokens)).flatten()
                                                    })
                                                } else {
                                                    None
                                                };
                                                (job, bracket)
                                            };
                                            let source_text = text.as_str();
                                            let caret = editing::cursor(ui.ctx(), id).primary.index.0;
                                            let (mut job, bracket) = build_job(source_text);
                                            if aids_on {
                                                paint_job_backgrounds(&mut job, source_text, caret, lua, settings, p, bracket.as_ref(), None);
                                            }
                                            let mut galley = ui.fonts_mut(|f| f.layout_job(job));
                                            // The current-line aid backs the caret's
                                            // visual row only: when its logical line
                                            // wraps, relayout with the aid on that row.
                                            let mut line_range: Option<std::ops::Range<usize>> = None;
                                            if aids_on
                                                && settings.highlight_current_line
                                                && settings.word_wrap
                                                && let Some(range) = caret_row_range(&galley, source_text, caret)
                                            {
                                                line_range = Some(range);
                                                let (mut job, _) = build_job(source_text);
                                                paint_job_backgrounds(
                                                    &mut job,
                                                    source_text,
                                                    caret,
                                                    lua,
                                                    settings,
                                                    p,
                                                    bracket.as_ref(),
                                                    line_range.as_ref(),
                                                );
                                                galley = ui.fonts_mut(|f| f.layout_job(job));
                                            }
                                            // A bracket mark split over wrapped rows is skipped.
                                            if let Some(pair) = &bracket
                                                && pair.iter().any(|range| {
                                                    crate::ui::chat::range_rects(&galley, egui::Pos2::ZERO, range.clone()).len() != 1
                                                })
                                            {
                                                let (mut job, _) = build_job(source_text);
                                                paint_job_backgrounds(&mut job, source_text, caret, lua, settings, p, None, line_range.as_ref());
                                                galley = ui.fonts_mut(|f| f.layout_job(job));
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
                                                .min_size(Vec2::new(0.0, viewport.height()))
                                                .frame(egui::Frame::NONE)
                                                .interactive(interactive)
                                                .show(ui)
                                        };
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
                                                        let typed = caret_now.and_then(|caret| {
                                                            e.tools.document(&source_text, lua).typed_word_min(&source_text, caret, lua, 0, settings.preprocessor)
                                                        });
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
                                                                            .document(&source_text, lua)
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
                                                            None => e.tools.popup = None,
                                                        }
                                                    }
                                        } else if !source_changed && e.tools.popup.is_some() {
                                                    let token = e.tools.popup.as_ref().map(|popup| (popup.start, popup.before.clone()));
                                                    let source_text = e.source.clone();
                                                    let typed =
                                                        caret_now.and_then(|caret| e.tools.document(&source_text, lua).typed_word_min(&source_text, caret, lua, 0, settings.preprocessor));
                                                    let same = typed.as_ref().is_some_and(|(start, before, _)| {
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
                                        if e.loaded && !ui.is_sizing_pass() {
                                            paint_aids(
                                                ui,
                                                p,
                                                settings,
                                                &output,
                                                if e.tools.processed { &e.tools.processed_source } else { &e.source },
                                                &font,
                                            );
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
                                            let tags = e.tools.pill_cache.cached(text);
                                            super::arg_pills::paint_tags(ui, p, text, &output, tags, &e.highlighter.colors, &font);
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
                                            super::completion::changed_region(&e.baseline, &e.source)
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
                                                nw: radius.nw,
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
                                        e.tools.prev_source = e.source.clone();
                                        if let Some(range) = output.cursor_range {
                                            let [first, last] = range.sorted_cursors();
                                            e.tools.prev_selection = first.index.0..last.index.0;
                                            e.tools.prev_caret = range.primary.index.0;
                                        }
                                    });
                                })
                        })
                        .inner;
                    if map_width > 0.0
                        && let Some(galley) = galley
                    {
                        minimap(ui, p, e, id, settings, &galley, &scroll_output, map_width);
                    }
                });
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
        p.raised.gamma_multiply(0.38),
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
fn split_tab_stops(job: &mut egui::text::LayoutJob, source: &str, tab: usize) {
    let tab = tab.clamp(1, 8);
    let mut stops: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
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

/// The reading aids painted over the background only: the indent guides
/// and the current line's empty remainder past its last glyph (the text
/// itself is backed by `paint_job_backgrounds`, behind the glyphs).
fn paint_aids(
    ui: &mut egui::Ui,
    p: &Palette,
    settings: &ScriptSettings,
    output: &egui::text_edit::TextEditOutput,
    text: &str,
    font: &egui::FontId,
) {
    let Some(range) = output.cursor_range else { return };
    let clip = output.text_clip_rect;
    let painter = ui.painter().with_clip_rect(clip);
    if settings.highlight_current_line {
        let rect = output.galley.pos_from_cursor(range.primary);
        if rect.height() >= 1.0 {
            let y = output.galley_pos.y + rect.min.y;
            let row_end = output
                .galley
                .rows
                .iter()
                .find(|row| (row.pos.y - rect.min.y).abs() < 0.5)
                .map_or(clip.left(), |row| output.galley_pos.x + row.rect().max.x);
            let band = egui::Rect::from_min_max(egui::pos2(row_end.max(clip.left()), y), egui::pos2(clip.right(), y + rect.height()))
                .intersect(clip);
            if band.width() > 0.0 && band.height() >= 1.0 {
                painter.rect_filled(band, 0.0, p.raised.gamma_multiply(0.38));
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
            let lines: Vec<&str> = text.split('\n').collect();
            let mut line = 0usize;
            let mut first = true;
            for row in &output.galley.rows {
                let y = output.galley_pos.y + row.pos.y;
                if y > clip.bottom() {
                    break;
                }
                if first
                    && y + row.height() >= clip.top()
                    && let Some(line_text) = lines.get(line)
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
                    line += 1;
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
) {
    let text = if e.tools.processed { &e.tools.processed_source } else { &e.source };
    let lua = e.lua();
    let generation = crate::lsl_keywords::generation();
    if e.tools.minimap_cache.as_ref().is_none_or(|(source, language, known, tab, _)| {
        source != text || *language != lua || *known != generation || *tab != settings.tab_width()
    }) {
        e.tools.minimap_cache = Some((
            text.clone(),
            lua,
            generation,
            settings.tab_width(),
            super::syntax::overview_lines(text, lua, settings.tab_width()),
        ));
    }
    let Some((_, _, _, _, lines)) = &e.tools.minimap_cache else {
        return;
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, scroll.inner_rect.height()), egui::Sense::click_and_drag());
    #[cfg(test)]
    {
        e.tools.overview_rect = Some(rect);
    }
    let painter = ui.painter().with_clip_rect(rect);
    // A faint panel instead of a separator line, square where it meets
    // the code and rounded at the frame's right edge, like the gutter.
    let radius = ui.visuals().window_corner_radius;
    painter.rect_filled(
        rect,
        egui::CornerRadius {
            ne: radius.ne,
            se: radius.se,
            ..Default::default()
        },
        settings.color(ColorRole::Background, p).lerp_to_gamma(p.raised, 0.18),
    );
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
        .map(|(line, _)| line.saturating_sub(e.first_line()))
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
            span = Some((x, right, settings.color(*role, p).gamma_multiply(0.92 * opacity)));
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

fn poll_files(ctx: &egui::Context, e: &mut Editor, id: Id, settings: &ScriptSettings, actions: &mut Vec<Action>) {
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                        |ui| source(ui, &p, e, id, &settings, 800.0, &Search::default()),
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
                    e.folding.sync(&e.source);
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
                                body(ui, &p, e, Id::unique("resize_source"), &mut settings, &mut prefs, &mut vec![]);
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
                        input.rect.height() >= gutter.height() - 0.5,
                        "clickable editor: {:?} / {editor:?}",
                        input.rect
                    );
                    assert!(editor.height() > if size.y > 800.0 { 600.0 } else { 120.0 }, "{editor:?}");
                    assert!(
                        (4.0..25.0).contains(&(editor.bottom() - gutter.bottom())),
                        "{editor:?} / {gutter:?}"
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
                |ui| source(ui, &p, e, id, &settings, 200.0, &Search::default()),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions);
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                    body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions);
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
            vec![(0..6, p.raised.gamma_multiply(0.38)), (6..11, p.raised.gamma_multiply(0.30))],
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
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 200.0))),
                    events,
                    ..Default::default()
                },
                |ui| status_bar(ui, p, e, settings, &mut actions),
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
        let (shapes, _) = run_bar(&ctx, &p, e, &mut settings, Vec::new());
        // the four 20pt button faces, left to right: minus, plus, wrap, minimap
        let mut buttons: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(rect) if rect.rect.width() == 20.0 && rect.rect.height() == 20.0 => Some(rect.rect),
                _ => None,
            })
            .collect();
        buttons.sort_by(|a, b| a.left().total_cmp(&b.left()));
        assert!(buttons.len() >= 4, "zoom and toggle buttons painted: {buttons:?}");
        let minus = buttons[0].center();
        let plus = buttons[1].center();
        let zoom_box = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(rect) if rect.rect.width() == 52.0 && rect.rect.height() == 20.0 => Some(rect.rect),
                _ => None,
            })
            .expect("the zoom number has its fixed slot");
        assert!(
            (zoom_box.center().y - minus.y).abs() < 0.6,
            "the zoom number centres on the steppers: {} vs {minus:?}",
            zoom_box.center().y
        );
        let wrap_icon = buttons[2].center();
        let minimap_icon = buttons[3].center();
        let drag_center = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.starts_with("13") => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
                _ => None,
            })
            .expect("the zoom number is painted");
        assert_eq!(settings.font_size, 13.0);
        // images left to right: minus, plus, wrap, minimap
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut Vec::new()),
            );
            output.textures_delta.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    time: Some(0.1),
                    focused: true,
                    ..Default::default()
                },
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut Vec::new()),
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
                    |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                    |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                    |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
                |ui| body(ui, &p, e, id, &mut settings, &mut prefs, &mut actions),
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
