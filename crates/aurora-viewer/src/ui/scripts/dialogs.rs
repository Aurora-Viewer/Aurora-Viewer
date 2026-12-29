// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatersearchreplace.cpp, newview/llfloatersearchreplace.h
//     Copyright (c) 2010-2013, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLFloaterSearchReplace and script preferences (Firestorm, LGPL 2.1).

use super::{
    editing, reference,
    settings::{ColorRole, ScriptSettings},
    syntax::Highlighter,
};
use crate::{
    theme::Palette,
    ui::widgets::{ChoiceList as _, Floater, choice_label, flat_button, icon_button, section_header, wrapping_tabs},
};
use egui::{Id, RichText, Vec2};

#[derive(Default)]
pub(super) struct Panels {
    pub preferences: Preferences,
    pub search: Search,
}

#[derive(Default)]
pub(super) struct Search {
    pub open: bool,
    pub query: String,
    pub replacement: String,
    pub insensitive: bool,
    pub whole_words: bool,
    pub up: bool,
    pub focus: bool,
    pub owner: Option<Id>,
    status: String,
    // Explicitly retain the current find result while Find / Replace owns focus.
    current: Option<std::ops::Range<usize>>,
}

impl Search {
    pub const WINDOW: &str = "script_search";
    const SIZE: Vec2 = Vec2::new(360.0, 216.0);
    const INLINE_FIELD_WIDTH: f32 = 140.0;
    const INLINE_BUTTON_PADDING: f32 = 4.0;

    pub fn inline_width(ui: &egui::Ui) -> f32 {
        let checkbox_width = |label: &str| {
            ui.painter()
                .layout_no_wrap(label.into(), egui::TextStyle::Button.resolve(ui.style()), ui.visuals().text_color())
                .size()
                .x
                + ui.spacing().icon_width
                + ui.spacing().icon_spacing
        };
        let first_row = Self::INLINE_FIELD_WIDTH
            + 8.0
            // Reserve a small result label beside the options.
            + 20.0
            + 3.0 * ui.spacing().item_spacing.x
            + checkbox_width(aurora_i18n::tr!("script-search-insensitive"))
            + checkbox_width(aurora_i18n::tr!("script-search-up"));
        let actions = [
            aurora_i18n::tr!("script-search-find"),
            aurora_i18n::tr!("script-search-replace"),
            aurora_i18n::tr!("script-search-replace-all"),
        ];
        let second_row = Self::INLINE_FIELD_WIDTH
            + 8.0
            + 4.0 * ui.spacing().item_spacing.x
            + actions
                .into_iter()
                .map(|label| {
                    ui.painter()
                        .layout_no_wrap(label.into(), egui::FontId::proportional(12.0), ui.visuals().text_color())
                        .size()
                        .x
                        + 2.0 * Self::INLINE_BUTTON_PADDING
                })
                .sum::<f32>()
            + checkbox_width(aurora_i18n::tr!("script-search-whole-words"));
        first_row.max(second_row).max(440.0)
    }

    pub fn inline_min_height(ui: &egui::Ui) -> f32 {
        2.0 * (ui.text_style_height(&egui::TextStyle::Body) + 4.0)
            .max(ui.text_style_height(&egui::TextStyle::Button))
            .max(20.0)
            + ui.spacing().item_spacing.y
    }

    pub fn owns(&self, id: Id) -> bool {
        self.open && self.owner == Some(id)
    }

    pub fn placement(ctx: &egui::Context, parent: egui::Rect, content_top: f32, prefer_left: bool) -> (egui::Pos2, bool) {
        let room = crate::ui::layout::work_area(ctx);
        let size = ctx
            .memory(|m| m.area_rect(Id::unique(Self::WINDOW)))
            .map_or(Self::SIZE, |r| r.size());
        let fits = |x| x >= room.left() && x + size.x <= room.right();
        let right = parent.right();
        let left = parent.left() - size.x;
        let sides = if prefer_left { [left, right] } else { [right, left] };
        let (x, y, overlap) = if let Some(x) = sides.into_iter().find(|&x| fits(x)) {
            (x, parent.top(), false)
        } else {
            (parent.right() - size.x, content_top, true)
        };
        (
            egui::pos2(
                x.clamp(room.left(), (room.right() - size.x).max(room.left())),
                y.clamp(room.top(), (room.bottom() - size.y).max(room.top())),
            ),
            overlap,
        )
    }

    // LLFloaterSearchReplace::show rebinds one shared search to its editor.
    pub fn begin(&mut self, ctx: &egui::Context, owner: Id, id: Id, source: &str) {
        if self.owner.is_none() {
            self.insensitive = true;
        }
        let selection = editing::bytes(source, editing::cursor(ctx, id));
        if !selection.is_empty() {
            self.query = source[selection].into();
        }
        self.open = true;
        self.focus = true;
        self.owner = Some(owner);
        self.refresh_selected_match(ctx, id, source);
        crate::ui::widgets::expand_floater(ctx, Self::WINDOW);
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, id: Id, source: &mut String, editable: bool, pos: egui::Pos2) {
        if !self.open {
            return;
        }
        let window = Id::unique(Self::WINDOW);
        // Adopt the narrower default once, retaining later manual resizes.
        let compact = ctx.data_mut(|d| {
            let key = window.with("compact_width_v1");
            let done = d.get_persisted::<bool>(key).unwrap_or(false);
            d.insert_persisted(key, true);
            !done
        });
        if compact {
            let height = ctx.memory(|m| m.area_rect(window)).map_or(Self::SIZE.y, |r| r.height());
            crate::ui::widgets::place_floater(ctx, Self::WINDOW, pos, Vec2::new(Self::SIZE.x, height.max(Self::SIZE.y)));
        }
        crate::ui::widgets::move_floater(ctx, Self::WINDOW, pos);
        if self.focus {
            ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, window));
        }
        let mut open = true;
        Floater::new(Self::WINDOW, aurora_i18n::tr!("script-search-title"), pos, Self::SIZE).show(ctx, p, &mut open, |ui| {
            self.controls(ui, p, id, source, editable, false);
        });
        self.open = open;
    }

    pub fn controls(&mut self, ui: &mut egui::Ui, p: &Palette, id: Id, source: &mut String, editable: bool, inline: bool) {
        let ctx = ui.ctx().clone();
        if let Some(owner) = self.owner {
            super::focus::claim(&ctx, ui.layer_id(), owner);
        }
        let window = Id::unique(Self::WINDOW);
        if inline {
            self.inline_controls(ui, p, id, source, editable);
            return;
        }
        ui.horizontal(|ui| {
            ui.label(aurora_i18n::tr!("script-search-query"));
            self.query_field(ui, p, id, source, 220.0);
        });
        ui.horizontal(|ui| {
            ui.label(aurora_i18n::tr!("script-search-replacement"));
            crate::ui::widgets::text_field(ui, editable, &mut self.replacement, |b, _| {
                egui::TextEdit::singleline(b).id(window.with("replacement")).desired_width(220.0)
            });
        });
        ui.horizontal(|ui| {
            let before = self.insensitive;
            crate::ui::widgets::checkbox(ui, p, &mut self.insensitive, aurora_i18n::tr!("script-search-insensitive"));
            if self.insensitive != before {
                self.refresh_selected_match(ui.ctx(), id, source);
            }
            crate::ui::widgets::checkbox(ui, p, &mut self.up, aurora_i18n::tr!("script-search-up"));
        });
        ui.horizontal(|ui| {
            let before = self.whole_words;
            crate::ui::widgets::checkbox(ui, p, &mut self.whole_words, aurora_i18n::tr!("script-search-whole-words"));
            if self.whole_words != before {
                self.refresh_selected_match(ui.ctx(), id, source);
            }
        });
        ui.horizontal(|ui| {
            if flat_button(ui, p, aurora_i18n::tr!("script-search-find")).clicked() {
                self.find(&ctx, id, source);
            }
            ui.add_enabled_ui(editable && !self.query.is_empty(), |ui| {
                if flat_button(ui, p, aurora_i18n::tr!("script-search-replace")).clicked() {
                    self.replace(&ctx, id, source);
                }
                if flat_button(ui, p, aurora_i18n::tr!("script-search-replace-all")).clicked() {
                    self.replace_all(&ctx, id, source);
                }
            });
        });
        ui.label(RichText::new(&self.status).color(p.muted));
    }

    fn query_field(&mut self, ui: &mut egui::Ui, p: &Palette, id: Id, source: &str, width: f32) {
        let response = crate::ui::widgets::search_text_edit(ui, p, &mut self.query, |edit| {
            edit.id(Id::unique(Self::WINDOW).with("query"))
                .hint_text(aurora_i18n::tr!("script-search-query"))
                .desired_width(width)
        })
        .on_hover_text(aurora_i18n::tr!("script-search-query"));
        if response.changed() {
            self.refresh_selected_match(ui.ctx(), id, source);
        }
        if !ui.is_sizing_pass() && ui.is_enabled() && std::mem::take(&mut self.focus) {
            editing::select(ui.ctx(), response.id, 0..self.query.chars().count(), true);
        }
        if (response.has_focus() || response.lost_focus()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
            self.find(ui.ctx(), id, source);
            response.request_focus();
        }
    }

    fn inline_controls(&mut self, ui: &mut egui::Ui, p: &Palette, id: Id, source: &mut String, editable: bool) {
        let ctx = ui.ctx().clone();
        let row_height = (ui.max_rect().height() - ui.spacing().item_spacing.y) / 2.0;
        // Two toolbar rows share the existing menu/toolbar height. Result
        // feedback stays beside the options, including its full hover text.
        ui.spacing_mut().interact_size.y = row_height;
        ui.spacing_mut().button_padding.y = 1.0;
        ui.spacing_mut().button_padding.x = Self::INLINE_BUTTON_PADDING;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.horizontal(|ui| {
            ui.set_min_height(row_height);
            self.query_field(ui, p, id, source, Self::INLINE_FIELD_WIDTH);
            let before_case = self.insensitive;
            crate::ui::widgets::checkbox(ui, p, &mut self.insensitive, aurora_i18n::tr!("script-search-insensitive"));
            crate::ui::widgets::checkbox(ui, p, &mut self.up, aurora_i18n::tr!("script-search-up"));
            if self.insensitive != before_case {
                self.refresh_selected_match(ui.ctx(), id, source);
            }
            if !self.status.is_empty() {
                ui.add(egui::Label::new(RichText::new(&self.status).small().color(p.muted)).truncate())
                    .on_hover_text(&self.status);
            }
        });
        ui.horizontal(|ui| {
            ui.set_min_height(row_height);
            crate::ui::widgets::text_field(ui, editable, &mut self.replacement, |b, _| {
                egui::TextEdit::singleline(b)
                    .id(Id::unique(Self::WINDOW).with("replacement"))
                    .hint_text(aurora_i18n::tr!("script-search-replacement"))
                    .desired_width(Self::INLINE_FIELD_WIDTH)
            })
            .on_hover_text(aurora_i18n::tr!("script-search-replacement"));
            let before = self.whole_words;
            crate::ui::widgets::checkbox(ui, p, &mut self.whole_words, aurora_i18n::tr!("script-search-whole-words"));
            if self.whole_words != before {
                self.refresh_selected_match(ui.ctx(), id, source);
            }
            if flat_button(ui, p, aurora_i18n::tr!("script-search-find")).clicked() {
                self.find(&ctx, id, source);
            }
            ui.add_enabled_ui(editable && !self.query.is_empty(), |ui| {
                if flat_button(ui, p, aurora_i18n::tr!("script-search-replace")).clicked() {
                    self.replace(&ctx, id, source);
                }
                if flat_button(ui, p, aurora_i18n::tr!("script-search-replace-all")).clicked() {
                    self.replace_all(&ctx, id, source);
                }
            });
        });
    }

    /// The last Find result, not merely the editor's native selection (which
    /// can become visually inactive while the Find / Replace floater has focus).
    /// Keep the remembered result only while the editor selection still
    /// agrees with it. egui keeps a selection only in the field with the
    /// keyboard: elsewhere it shrinks to its moving end, the start of the
    /// match when it was selected right to left, else its end.
    fn current_match(&self, ctx: &egui::Context, id: Id, matches: &[std::ops::Range<usize>]) -> Option<std::ops::Range<usize>> {
        let current = self.current.as_ref()?;
        let [start, end] = editing::cursor(ctx, id).sorted_cursors();
        let selected = start.index.0..end.index.0;
        let caret_at_edge = selected.is_empty() && (selected.start == current.start || selected.start == current.end);

        (matches.contains(current) && (selected == *current || caret_at_edge)).then(|| current.clone())
    }

    pub(super) fn active_range_from_matches(
        &self,
        ctx: &egui::Context,
        id: Id,
        matches: &[std::ops::Range<usize>],
    ) -> Option<std::ops::Range<usize>> {
        if !self.open || self.query.is_empty() {
            return None;
        }
        self.current_match(ctx, id, matches)
    }

    /// Test helper: exercise active-result validation independently of the UI.
    #[cfg(test)]
    pub(super) fn active_range(&self, ctx: &egui::Context, id: Id, source: &str) -> Option<std::ops::Range<usize>> {
        let matches = editing::matches_filtered(source, &self.query, self.insensitive, self.whole_words);
        self.active_range_from_matches(ctx, id, &matches)
    }

    /// Refresh the active match without moving the editor's selection.
    /// Opening Find and changing its options only update highlighting.
    fn refresh_selected_match(&mut self, ctx: &egui::Context, id: Id, source: &str) {
        let [start, end] = editing::cursor(ctx, id).sorted_cursors();
        let selected = start.index.0..end.index.0;
        let matches = editing::matches_filtered(source, &self.query, self.insensitive, self.whole_words);
        // A selected match becomes the current one; otherwise the match Find
        // went to stays current while the caret egui left on it has not moved
        // (Ctrl+F again after Find, or an option that keeps it a match).
        self.current = if matches.contains(&selected) {
            Some(selected)
        } else {
            self.current_match(ctx, id, &matches)
        };
        self.status.clear();
        ctx.request_repaint();
    }

    pub fn find(&mut self, ctx: &egui::Context, id: Id, source: &str) {
        let matches = editing::matches_filtered(source, &self.query, self.insensitive, self.whole_words);
        let range = editing::cursor(ctx, id).sorted_cursors();
        let native = range[0].index.0..range[1].index.0;
        let from = self.current_match(ctx, id, &matches).unwrap_or(native);
        if let Some(found) = editing::next_match(&matches, from, self.up) {
            editing::select(ctx, id, found.clone(), false);
            self.current = Some(found);
            self.status.clear();
        } else {
            self.current = None;
            self.status = aurora_i18n::tr!("script-search-not-found").into();
        }
    }

    fn replace(&mut self, ctx: &egui::Context, id: Id, source: &mut String) {
        let range = editing::cursor(ctx, id).sorted_cursors();
        let native = range[0].index.0..range[1].index.0;
        let matches = editing::matches_filtered(source, &self.query, self.insensitive, self.whole_words);
        let selected = if matches.contains(&native) {
            native
        } else {
            self.current_match(ctx, id, &matches).unwrap_or(native)
        };
        if matches.contains(&selected) && !editing::replace(ctx, id, source, selected, &self.replacement) {
            self.status = aurora_i18n::tr!("script-source-too-large").into();
            return;
        }
        self.current = None;
        self.find(ctx, id, source);
    }

    fn replace_all(&mut self, ctx: &egui::Context, id: Id, source: &mut String) {
        let ranges = editing::matches_filtered(source, &self.query, self.insensitive, self.whole_words);
        let count = ranges.len();
        if count == 0 {
            self.status = aurora_i18n::tr!("script-search-not-found").into();
            return;
        }
        let output = editing::replaced_all(source, &ranges, &self.replacement);
        if output.len() > aurora_net::scripts::MAX_SOURCE {
            self.status = aurora_i18n::tr!("script-source-too-large").into();
            return;
        }
        editing::replace_text(ctx, id, source, 0..source.chars().count(), &output);
        self.current = None;
        self.status = aurora_i18n::tr!("script-search-replaced", count = count as i64);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PrefsPage {
    #[default]
    Look,
    Editing,
    Preprocessing,
    Optimizations,
    External,
}

impl PrefsPage {
    const ALL: [Self; 5] = [Self::Look, Self::Editing, Self::Preprocessing, Self::Optimizations, Self::External];

    fn icon(self) -> &'static str {
        match self {
            Self::Look => "palette-filled",
            Self::Editing => "keyboard-filled",
            Self::Preprocessing => "replace-filled",
            Self::Optimizations => "gauge-filled",
            Self::External => "external-link-filled",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Look => aurora_i18n::tr!("script-preferences-page-look"),
            Self::Editing => aurora_i18n::tr!("script-preferences-page-editing"),
            Self::Preprocessing => aurora_i18n::tr!("script-preferences-page-preprocessing"),
            Self::Optimizations => aurora_i18n::tr!("script-preferences-page-optimizations"),
            Self::External => aurora_i18n::tr!("script-preferences-page-external"),
        }
    }

    fn scroll_id(self) -> &'static str {
        match self {
            Self::Look => "script_prefs_look",
            Self::Editing => "script_prefs_editing",
            Self::Preprocessing => "script_prefs_preprocessing",
            Self::Optimizations => "script_prefs_optimizations",
            Self::External => "script_prefs_external",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|page| *page == self).unwrap_or(0)
    }
}

#[derive(Default)]
pub(super) struct Preferences {
    pub open: bool,
    page: PrefsPage,
    preview: Highlighter,
    directory: Option<std::sync::mpsc::Receiver<Option<String>>>,
}

impl Preferences {
    pub(super) const WINDOW: &str = "script_preferences";
    const SIZE: Vec2 = Vec2::new(760.0, 640.0);

    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, settings: &mut ScriptSettings) -> bool {
        if !self.open {
            return false;
        }
        let before = settings.clone();
        if let Some(result) = self.directory.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.directory = None;
            if let Some(path) = result {
                settings.include_directory = path;
            }
        }
        let mut open = self.open;
        Floater::new(
            Self::WINDOW,
            aurora_i18n::tr!("script-preferences-title"),
            ctx.content_rect().center() - Vec2::new(380.0, 320.0),
            Self::SIZE,
        )
        .show(ctx, p, &mut open, |ui| {
            // the flat tab strip of the Preferences window (`options::page_area`)
            let labels: Vec<(&str, bool)> = PrefsPage::ALL.iter().map(|page| (page.title(), true)).collect();
            let mut selected = self.page.index();
            if wrapping_tabs(ui, p, &mut selected, &labels) {
                self.page = PrefsPage::ALL[selected];
            }
            ui.add_space(8.0);
            let scroll_id = self.page.scroll_id();
            crate::ui::scroll_area::ScrollArea::vertical().id_salt(scroll_id).show(ui, |ui| {
                // each page gets its own widget IDs, so a switch's animation or
                // focus on one page cannot leak into another page's same switch
                ui.push_id(scroll_id, |ui| match self.page {
                    PrefsPage::Look => self.look_page(ui, p, settings),
                    PrefsPage::Editing => self.editing_page(ui, p, settings),
                    PrefsPage::Preprocessing => self.preprocessing_page(ui, p, settings),
                    PrefsPage::Optimizations => self.optimizations_page(ui, p, settings),
                    PrefsPage::External => self.external_page(ui, p, settings),
                });
            });
        });
        self.open = open;
        *settings != before
    }

    fn look_page(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings) {
        crate::ui::fonts::install_editor(ui.ctx(), &settings.editor_font_family, settings.tab_width() as f32);
        section_header(ui, p, PrefsPage::Look.icon(), PrefsPage::Look.title());
        ui.label(aurora_i18n::tr!("script-preferences-colors"));
        egui::Grid::new("script_colors").num_columns(4).show(ui, |ui| {
            for (i, role) in ColorRole::ALL.into_iter().enumerate() {
                let mut color = settings.color(role, p).to_srgba_unmultiplied();
                if crate::ui::widgets::color_button(ui, p, ("script_color", i), &mut color, true).changed() {
                    settings.colors.insert(role, color);
                }
                ui.label(role.label());
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        if flat_button(ui, p, aurora_i18n::tr!("script-preferences-reset-colors")).clicked() {
            settings.colors.clear();
        }
        ui.horizontal(|ui| {
            ui.label(aurora_i18n::tr!("script-preferences-font-size"));
            ui.add(egui::DragValue::new(&mut settings.font_size).range(8.0..=32.0));
        });
        ui.horizontal(|ui| {
            ui.label(aurora_i18n::tr!("script-preferences-editor-font"));
            let scanned = crate::ui::fonts::system_fonts_ready();
            if scanned.is_none() {
                ui.ctx().request_repaint();
            }
            let offered = scanned.map_or_else(Vec::new, crate::ui::fonts::coding_fonts);
            let current = offered
                .iter()
                .find(|font| font.name.eq_ignore_ascii_case(&settings.editor_font_family))
                .map(|font| font.name.as_str());
            let shown = current.unwrap_or_else(|| aurora_i18n::tr!("script-editor-font-builtin"));
            let mut picked: Option<String> = None;
            egui::ComboBox::from_id_salt("script_editor_font")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(current.is_none(), aurora_i18n::tr!("script-editor-font-builtin"))
                        .clicked()
                    {
                        picked = Some(String::new());
                    }
                    for font in &offered {
                        if ui.selectable_label(current == Some(font.name.as_str()), &font.name).clicked() {
                            picked = Some(font.name.clone());
                        }
                    }
                });
            if let Some(choice) = picked {
                settings.editor_font_family = choice;
            }
        });
        ui.horizontal(|ui| {
            ui.label(aurora_i18n::tr!("script-preferences-tab-size"));
            ui.add(egui::DragValue::new(&mut settings.tab_size).range(2..=8));
        });
        let raw_preview = "/* LSL */\ninteger counter = 0;\ndefault\n{\n    state_entry()\n    {\n        string greeting = \"Hello\";\n\t\tllSay(PUBLIC_CHANNEL, greeting);\n    }\n}";
        let preview: String = raw_preview
            .lines()
            .map(|line| {
                let mut out = String::new();
                let mut rest = line;
                while let Some(stripped) = rest.strip_prefix('\t') {
                    out.push_str(&" ".repeat(settings.tab_width()));
                    rest = stripped;
                }
                out.push_str(rest);
                out
            })
            .collect::<Vec<_>>()
            .join("\n");
        egui::Frame::new()
            .fill(settings.color(ColorRole::Background, p))
            .stroke(super::view::surface_stroke(p))
            .inner_margin(5.0)
            .show(ui, |ui| {
                ui.add(egui::Label::new(self.preview.custom(
                    &preview,
                    p,
                    settings.editor_font(ui.ctx()),
                    settings,
                    "",
                    false,
                    false,
                    false,
                )));
            });
    }

    fn editing_page(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings) {
        section_header(ui, p, PrefsPage::Editing.icon(), PrefsPage::Editing.title());
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.single_window, aurora_i18n::tr!("script-single-window-mode"));
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.minimap, aurora_i18n::tr!("script-preferences-minimap"));
        ui.add_enabled_ui(settings.minimap, |ui| {
            ui.horizontal(|ui| {
                ui.label(aurora_i18n::tr!("script-preferences-minimap-width"));
                ui.add(egui::DragValue::new(&mut settings.minimap_width).range(40..=100));
                ui.label(aurora_i18n::tr!("script-preferences-minimap-opacity"));
                ui.add(egui::DragValue::new(&mut settings.minimap_opacity).range(10..=100).suffix(" %"));
            });
        });
        crate::ui::widgets::divider(ui, p);
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.word_wrap, aurora_i18n::tr!("script-preferences-word-wrap"));
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.param_pills, aurora_i18n::tr!("script-preferences-param-pills"));
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.completion_popup, aurora_i18n::tr!("script-toggle-completion"));
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.indent_guides, aurora_i18n::tr!("script-toggle-indent-guides"));
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.change_bars, aurora_i18n::tr!("script-toggle-change-bars"));
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.highlight_word,
            aurora_i18n::tr!("script-toggle-word-highlight"),
        );
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.highlight_bracket,
            aurora_i18n::tr!("script-toggle-bracket-highlight"),
        );
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.highlight_current_line,
            aurora_i18n::tr!("script-toggle-current-line"),
        );
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.search_prefer_left,
            aurora_i18n::tr!("script-preferences-search-left"),
        );
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.search_inline,
            aurora_i18n::tr!("script-preferences-search-inline"),
        );
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.convert_tabs,
            aurora_i18n::tr!("script-preferences-convert-tabs"),
        );
    }

    fn preprocessing_page(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings) {
        section_header(ui, p, PrefsPage::Preprocessing.icon(), PrefsPage::Preprocessing.title());
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.preprocessor,
            aurora_i18n::tr!("script-preferences-preprocessor"),
        );
        ui.add_enabled_ui(settings.preprocessor, |ui| {
            crate::ui::widgets::switch_labeled(ui, p, &mut settings.optimize, aurora_i18n::tr!("script-opt-unused"));
            crate::ui::widgets::switch_labeled(ui, p, &mut settings.switches, aurora_i18n::tr!("script-preferences-switches"));
            crate::ui::widgets::switch_labeled(ui, p, &mut settings.lazy_lists, aurora_i18n::tr!("script-preferences-lazy-lists"));
            crate::ui::widgets::switch_labeled(
                ui,
                p,
                &mut settings.disk_includes,
                aurora_i18n::tr!("script-preferences-disk-includes"),
            );
            ui.label(aurora_i18n::tr!("script-preferences-include-path"));
            ui.add_enabled_ui(settings.disk_includes, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut settings.include_directory).desired_width(370.0));
                    let choose = aurora_i18n::tr!("script-preferences-choose-directory");
                    if icon_button(ui, p, "folder-open-filled", choose, self.directory.is_none()) {
                        let (tx, rx) = std::sync::mpsc::channel();
                        let directory = settings.include_directory.clone();
                        self.directory = Some(rx);
                        std::thread::spawn(move || {
                            let path = rfd::FileDialog::new()
                                .set_directory(directory)
                                .pick_folder()
                                .map(|p| p.display().to_string());
                            let _ = tx.send(path);
                        });
                    }
                });
            });
        });
    }

    /// Open the window on the Optimizations page (the demo's capture mode).
    pub(super) fn open_optimizations(&mut self) {
        self.open = true;
        self.page = PrefsPage::Optimizations;
    }

    fn optimizations_page(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings) {
        section_header(ui, p, PrefsPage::Optimizations.icon(), PrefsPage::Optimizations.title());
        ui.label(RichText::new(aurora_i18n::tr!("script-opt-intro")).small().color(p.muted));
        if !settings.preprocessor {
            ui.label(
                RichText::new(aurora_i18n::tr!("script-opt-needs-preprocessor"))
                    .small()
                    .color(p.muted),
            );
        }
        ui.add_space(6.0);
        let small_size = ui.style().text_styles.get(&egui::TextStyle::Small).map_or(11.0, |font| font.size);
        let code_font = crate::ui::fonts::editor_font(ui.ctx(), &settings.editor_font_family, small_size);
        // Disabled while the preprocessor is off; the saved choices
        // stay. Two columns when the page is wide enough for them
        // (five switches each) so all ten rows show without scrolling;
        // one column when it is not.
        ui.add_enabled_ui(settings.preprocessor, |ui| {
            if ui.available_width() >= 520.0 {
                ui.columns(2, |cols| {
                    optimization_switch(
                        &mut cols[0],
                        p,
                        &mut settings.optimize,
                        aurora_i18n::tr!("script-opt-unused"),
                        aurora_i18n::tr!("script-opt-unused-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[0],
                        p,
                        &mut settings.optimize_defaults,
                        aurora_i18n::tr!("script-opt-defaults"),
                        aurora_i18n::tr!("script-opt-defaults-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[0],
                        p,
                        &mut settings.optimize_casts,
                        aurora_i18n::tr!("script-opt-casts"),
                        aurora_i18n::tr!("script-opt-casts-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[0],
                        p,
                        &mut settings.optimize_const_globals,
                        aurora_i18n::tr!("script-opt-const-globals"),
                        aurora_i18n::tr!("script-opt-const-globals-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[0],
                        p,
                        &mut settings.optimize_short_names,
                        aurora_i18n::tr!("script-opt-short-names"),
                        aurora_i18n::tr!("script-opt-short-names-hint"),
                        true,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[1],
                        p,
                        &mut settings.optimize_inline,
                        aurora_i18n::tr!("script-opt-inline"),
                        aurora_i18n::tr!("script-opt-inline-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[1],
                        p,
                        &mut settings.optimize_folding,
                        aurora_i18n::tr!("script-opt-folding"),
                        aurora_i18n::tr!("script-opt-folding-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[1],
                        p,
                        &mut settings.optimize_local_constants,
                        aurora_i18n::tr!("script-opt-local-constants"),
                        aurora_i18n::tr!("script-opt-local-constants-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[1],
                        p,
                        &mut settings.optimize_increments,
                        aurora_i18n::tr!("script-opt-increments"),
                        aurora_i18n::tr!("script-opt-increments-hint"),
                        false,
                        code_font.clone(),
                    );
                    optimization_switch(
                        &mut cols[1],
                        p,
                        &mut settings.optimize_builtin_folds,
                        aurora_i18n::tr!("script-opt-builtins"),
                        aurora_i18n::tr!("script-opt-builtins-hint"),
                        false,
                        code_font.clone(),
                    );
                });
            } else {
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize,
                    aurora_i18n::tr!("script-opt-unused"),
                    aurora_i18n::tr!("script-opt-unused-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_defaults,
                    aurora_i18n::tr!("script-opt-defaults"),
                    aurora_i18n::tr!("script-opt-defaults-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_casts,
                    aurora_i18n::tr!("script-opt-casts"),
                    aurora_i18n::tr!("script-opt-casts-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_const_globals,
                    aurora_i18n::tr!("script-opt-const-globals"),
                    aurora_i18n::tr!("script-opt-const-globals-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_short_names,
                    aurora_i18n::tr!("script-opt-short-names"),
                    aurora_i18n::tr!("script-opt-short-names-hint"),
                    true,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_inline,
                    aurora_i18n::tr!("script-opt-inline"),
                    aurora_i18n::tr!("script-opt-inline-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_folding,
                    aurora_i18n::tr!("script-opt-folding"),
                    aurora_i18n::tr!("script-opt-folding-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_local_constants,
                    aurora_i18n::tr!("script-opt-local-constants"),
                    aurora_i18n::tr!("script-opt-local-constants-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_increments,
                    aurora_i18n::tr!("script-opt-increments"),
                    aurora_i18n::tr!("script-opt-increments-hint"),
                    false,
                    code_font.clone(),
                );
                optimization_switch(
                    ui,
                    p,
                    &mut settings.optimize_builtin_folds,
                    aurora_i18n::tr!("script-opt-builtins"),
                    aurora_i18n::tr!("script-opt-builtins-hint"),
                    false,
                    code_font.clone(),
                );
            }
        });
    }

    fn external_page(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &mut ScriptSettings) {
        section_header(ui, p, PrefsPage::External.icon(), PrefsPage::External.title());
        crate::ui::widgets::switch_labeled(ui, p, &mut settings.recompile, aurora_i18n::tr!("script-preferences-recompile"));
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.owner_say_debug,
            aurora_i18n::tr!("script-preferences-owner-say"),
        );
        ui.label(aurora_i18n::tr!("script-preferences-external"));
        ui.text_edit_singleline(&mut settings.external_editor);
        ui.label(
            RichText::new(aurora_i18n::tr!("script-preferences-external-hint"))
                .small()
                .color(p.muted),
        );
        crate::ui::widgets::divider(ui, p);
        // LLScriptEditorWSServer's settings (floater_scripting_settings.xml)
        crate::ui::widgets::switch_labeled(
            ui,
            p,
            &mut settings.websocket_sync,
            aurora_i18n::tr!("script-preferences-websocket"),
        );
        ui.add_enabled_ui(settings.websocket_sync, |ui| {
            ui.horizontal(|ui| {
                ui.label(aurora_i18n::tr!("script-preferences-websocket-port"));
                ui.add(egui::DragValue::new(&mut settings.websocket_port).range(1024..=u16::MAX));
            });
            crate::ui::widgets::switch_labeled(
                ui,
                p,
                &mut settings.websocket_forward_debug,
                aurora_i18n::tr!("script-preferences-websocket-debug"),
            );
        });
        ui.label(
            RichText::new(aurora_i18n::tr!("script-preferences-websocket-hint"))
                .small()
                .color(p.muted),
        );
    }
}

/// Split a hint into plain and code spans at its backticks. An odd
/// number of backticks (an unmatched one) leaves the whole hint plain.
fn hint_sections(hint: &str) -> Vec<(&str, bool)> {
    if !hint.matches('`').count().is_multiple_of(2) {
        return vec![(hint, false)];
    }
    let mut sections = Vec::new();
    let mut code = false;
    for part in hint.split('`') {
        if !part.is_empty() {
            sections.push((part, code));
        }
        code = !code;
    }
    sections
}

/// One optimization pass switch with its hint, as drawn on the
/// Optimisations page: the hint sits under the label, indented by
/// the switch and its spacing, with code spans in the editor font,
/// and a wider gap after it than before it so each switch and hint
/// read as one group. `warning` marks the one hint with a real
/// downside (shortened names) with the alert glyph.
fn optimization_switch(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut bool,
    label: &'static str,
    hint: &'static str,
    warning: bool,
    code_font: egui::FontId,
) {
    crate::ui::widgets::switch_labeled_wrapped(ui, p, value, label);
    ui.add_space(1.0);
    ui.horizontal_top(|ui| {
        ui.add_space(crate::ui::widgets::SWITCH_SIZE.x + ui.spacing().item_spacing.x);
        if warning {
            crate::ui::widgets::glyph(ui, "alert-triangle-filled", p.warn, 12.0);
            ui.add_space(2.0);
        }
        let small = ui
            .style()
            .text_styles
            .get(&egui::TextStyle::Small)
            .cloned()
            .unwrap_or_else(|| egui::FontId::proportional(11.0));
        let mut job = egui::text::LayoutJob::default();
        for (text, code) in hint_sections(hint) {
            let format = egui::text::TextFormat {
                font_id: if code { code_font.clone() } else { small.clone() },
                color: p.muted,
                ..Default::default()
            };
            job.append(text, 0.0, format);
        }
        ui.add(egui::Label::new(job).wrap());
    });
    ui.add_space(8.0);
}

#[derive(Default)]
pub(super) struct Help {
    pub open: bool,
    pub keyword: String,
    /// The script is SLua: its words and help are Lua's.
    pub lua: bool,
    history: Vec<String>,
    at: usize,
    filter: String,
}

impl Help {
    pub fn visit(&mut self, name: &str) {
        if reference::get(name, self.lua).is_none() || self.keyword == name {
            return;
        }
        self.history.truncate(self.at + 1);
        self.history.push(name.into());
        self.at = self.history.len() - 1;
        self.keyword = name.into();
    }
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, id: Id, source: &str, settings: &mut ScriptSettings) -> bool {
        if !self.open {
            return false;
        }
        if settings.help_follows_cursor {
            self.visit(editing::word(source, editing::cursor(ctx, id).primary.index.0, self.lua));
        }
        let before = settings.help_follows_cursor;
        Floater::new(
            &format!("{id:?}_help"),
            aurora_i18n::tr!("script-help-keyword"),
            ctx.content_rect().center() + Vec2::new(100.0, -220.0),
            Vec2::new(510.0, 410.0),
        )
        .show(ctx, p, &mut self.open, |ui| {
            ui.horizontal(|ui| {
                if icon_button(ui, p, "arrow-left", aurora_i18n::tr!("common-previous"), self.at > 0) {
                    self.at -= 1;
                    self.keyword.clone_from(&self.history[self.at]);
                }
                if icon_button(
                    ui,
                    p,
                    "arrow-right",
                    aurora_i18n::tr!("script-help-forward"),
                    self.at + 1 < self.history.len(),
                ) {
                    self.at += 1;
                    self.keyword.clone_from(&self.history[self.at]);
                }
                crate::ui::widgets::checkbox(ui, p, &mut settings.help_follows_cursor, aurora_i18n::tr!("script-help-follow"));
            });
            crate::ui::widgets::search_text_edit(ui, p, &mut self.filter, |edit| edit);
            let mut selected = None;
            egui::ComboBox::from_id_salt((id, "help_word"))
                .selected_text(&self.keyword)
                .show_choices_within(ui, 220.0, |ui| {
                    for entry in reference::all(self.lua)
                        .iter()
                        .filter(|e| self.filter.is_empty() || e.name.to_lowercase().contains(&self.filter.to_lowercase()))
                    {
                        if choice_label(ui, entry.name == self.keyword, &entry.name).clicked() {
                            selected = Some(entry.name.clone());
                        }
                    }
                });
            if let Some(name) = selected
                && self.keyword != name
            {
                self.history.truncate(self.at + 1);
                self.history.push(name.clone());
                self.at = self.history.len() - 1;
                self.keyword = name;
            }
            if let Some(entry) = reference::get(&self.keyword, self.lua) {
                ui.label(RichText::new(&entry.signature).monospace().color(p.teal));
                crate::ui::scroll_area::ScrollArea::vertical().max_height(225.0).show(ui, |ui| {
                    ui.label(&entry.tooltip);
                });
                ui.hyperlink_to(aurora_i18n::tr!("script-help-wiki"), reference::url(&entry.name, self.lua));
            } else {
                ui.label(aurora_i18n::tr!("script-help-select"));
            }
        });
        settings.help_follows_cursor != before
    }
}

/// The keys this editor actually handles, grouped for the shortcuts
/// dialog: (group title key, group icon, rows of (label key, bindings)).
pub(super) fn shortcut_groups() -> Vec<(&'static str, &'static str, Vec<(&'static str, Vec<crate::keybinds::Binding>)>)> {
    use crate::keybinds::{Binding, Input};
    let key = |code: &str, ctrl: bool, shift: bool| Binding {
        input: Input::Key(code.to_owned()),
        ctrl,
        shift,
        alt: false,
    };
    let plain = |code: &str| key(code, false, false);
    vec![
        (
            "script-shortcuts-completion",
            "sparkles-filled",
            vec![
                ("script-shortcuts-move", vec![plain("ArrowUp"), plain("ArrowDown")]),
                ("script-shortcuts-accept", vec![plain("Enter"), plain("Tab")]),
                ("script-shortcuts-dismiss-list", vec![plain("Escape")]),
                ("script-shortcuts-open", vec![key("Space", true, false)]),
            ],
        ),
        (
            "script-shortcuts-snippets",
            "wand",
            vec![
                ("script-shortcuts-next", vec![plain("Tab")]),
                ("script-shortcuts-prev", vec![key("Tab", false, true)]),
                ("script-shortcuts-end-fill", vec![plain("Escape")]),
            ],
        ),
        (
            "script-shortcuts-editing",
            "keyboard-filled",
            vec![
                ("script-shortcuts-indent", vec![plain("Tab")]),
                ("script-shortcuts-outdent", vec![key("Tab", false, true)]),
                (
                    "script-shortcuts-line-comment",
                    vec![key("KeyK", true, false), key("Slash", true, false)],
                ),
                ("script-shortcuts-block-comment", vec![key("KeyK", true, true)]),
                ("script-shortcuts-undo", vec![key("KeyZ", true, false)]),
                ("script-shortcuts-redo", vec![key("KeyY", true, false)]),
            ],
        ),
        (
            "script-shortcuts-navigation",
            "compass-filled",
            vec![
                ("script-shortcuts-find", vec![key("KeyF", true, false)]),
                ("script-shortcuts-goto-line", vec![key("KeyG", true, false)]),
                (
                    "script-shortcuts-definition",
                    vec![Binding {
                        input: Input::Mouse("Left".to_owned()),
                        ctrl: true,
                        shift: false,
                        alt: false,
                    }],
                ),
            ],
        ),
    ]
}

#[derive(Default)]
pub(super) struct Shortcuts {
    pub open: bool,
}

impl Shortcuts {
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, id: Id) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        Floater::new(
            &format!("{id:?}_shortcuts"),
            aurora_i18n::tr!("script-shortcuts-title"),
            ctx.content_rect().center() + Vec2::new(100.0, -220.0),
            Vec2::new(510.0, 430.0),
        )
        .show(ctx, p, &mut open, |ui| {
            crate::ui::scroll_area::ScrollArea::vertical().show(ui, |ui| {
                for (title_key, icon, rows) in shortcut_groups() {
                    section_header(ui, p, icon, aurora_i18n::text(title_key));
                    for (label_key, bindings) in &rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let caps_list: Vec<Vec<crate::ui::widgets::keycap::Keycap>> = bindings
                                .iter()
                                .map(|binding| crate::ui::widgets::keycap::caps(ui, binding, p.panel))
                                .collect();
                            let total: f32 = caps_list
                                .iter()
                                .map(|caps| crate::ui::widgets::keycap::row_width(caps))
                                .sum::<f32>()
                                + 8.0 * caps_list.len().saturating_sub(1) as f32;
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(total, 20.0), egui::Sense::hover());
                            let mut x = rect.left();
                            for caps in &caps_list {
                                crate::ui::widgets::keycap::paint_row(ui, p, caps, egui::pos2(x, rect.center().y), p.panel);
                                x += crate::ui::widgets::keycap::row_width(caps) + 8.0;
                            }
                            ui.add_space(8.0);
                            ui.label(aurora_i18n::text(label_key));
                        });
                    }
                    ui.add_space(6.0);
                }
            });
        });
        self.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_help_s_words_open_on_the_current_one() {
        use crate::ui::widgets::choice_tests::{assert_opens_on, opened};
        let mut help = Help {
            open: true,
            keyword: "llSay".into(),
            ..Default::default()
        };
        let mut settings = ScriptSettings::default();
        let p = crate::theme::Theme::default().palette();
        let texts = opened("llSay", |ui| {
            help.show(ui.ctx(), &p, Id::unique("script_help_words"), "", &mut settings);
        });
        assert_opens_on(&texts, "llSay", &reference::all(false)[0].name);
        assert_eq!(help.keyword, "llSay");
    }

    #[test]
    fn opening_find_preserves_the_selected_match_and_replaces_that_one() {
        let ctx = egui::Context::default();
        let id = Id::unique("script_preserve_selection");
        let mut source = "hi high hi_there hi".to_owned();
        let last = source.chars().count() - 2;

        editing::select(&ctx, id, last..last + 2, true);
        let before = editing::cursor(&ctx, id).as_sorted_char_range();

        let mut search = Search {
            replacement: "HELLO".into(),
            whole_words: true,
            ..Default::default()
        };

        search.begin(&ctx, id, id, &source);

        assert_eq!(search.query, "hi");
        assert_eq!(search.active_range(&ctx, id, &source), Some(last..last + 2));
        assert_eq!(editing::cursor(&ctx, id).as_sorted_char_range(), before);

        search.replace(&ctx, id, &mut source);
        assert_eq!(source, "hi high hi_there HELLO");
    }

    #[test]
    fn refreshing_the_query_does_not_move_the_selection() {
        let ctx = egui::Context::default();
        let id = Id::unique("script_query_preserves_selection");
        let source = "hi high hi".to_owned();

        editing::select(&ctx, id, 8..10, true);

        let mut search = Search {
            open: true,
            query: "hi".into(),
            whole_words: true,
            ..Default::default()
        };

        search.refresh_selected_match(&ctx, id, &source);
        assert_eq!(search.active_range(&ctx, id, &source), Some(8..10));

        search.query = "high".into();
        search.refresh_selected_match(&ctx, id, &source);

        assert_eq!(search.active_range(&ctx, id, &source), None);
        assert_eq!(
            editing::cursor(&ctx, id).as_sorted_char_range(),
            egui::text::CharIndex(8)..egui::text::CharIndex(10)
        );
    }

    #[test]
    fn active_result_survives_find_window_focus_and_clears_for_a_different_query() {
        let ctx = egui::Context::default();
        let id = Id::unique("script_active_search");
        let source = "\u{C9}t\u{E9} \u{E9}t\u{E9} \u{C9}T\u{C9}";
        let mut search = Search {
            open: true,
            query: "\u{E9}t\u{E9}".into(),
            insensitive: true,
            ..Default::default()
        };
        search.find(&ctx, id, source);
        assert_eq!(search.active_range(&ctx, id, source), Some(0..3));
        // The Find field owns keyboard focus; active navigation must still
        // advance and the active result must remain available for painting.
        ctx.memory_mut(|m| m.request_focus(Id::unique("script_search_field")));
        search.find(&ctx, id, source);
        assert_eq!(search.active_range(&ctx, id, source), Some(4..7));
        search.up = true;
        search.find(&ctx, id, source);
        assert_eq!(search.active_range(&ctx, id, source), Some(0..3));
        search.query = "missing".into();
        assert_eq!(search.active_range(&ctx, id, source), None);
        search.open = false;
        assert_eq!(search.active_range(&ctx, id, source), None);
    }

    #[test]
    fn moving_the_caret_changes_where_find_continues() {
        let ctx = egui::Context::default();
        let id = Id::unique("script_moved_caret");
        let source = "hit gap hit gap hit";

        let mut search = Search {
            open: true,
            query: "hit".into(),
            ..Default::default()
        };

        search.find(&ctx, id, source);
        assert_eq!(search.active_range(&ctx, id, source), Some(0..3));

        // Move the caret beyond the second hit. The next result must
        // come after the caret, not after the remembered first hit.
        editing::select(&ctx, id, 12..12, true);

        assert_eq!(search.active_range(&ctx, id, source), None);

        search.find(&ctx, id, source);
        assert_eq!(search.active_range(&ctx, id, source), Some(16..19));
    }

    #[test]
    fn replace_does_not_change_a_stale_result_after_caret_movement() {
        let ctx = egui::Context::default();
        let id = Id::unique("script_stale_replace");
        let mut source = "hit gap hit gap hit".to_owned();

        let mut search = Search {
            open: true,
            query: "hit".into(),
            replacement: "DONE".into(),
            ..Default::default()
        };

        search.find(&ctx, id, &source);
        assert_eq!(search.active_range(&ctx, id, &source), Some(0..3));

        // The caret is now between the first and second matches.
        // Replace must not change the old remembered result.
        editing::select(&ctx, id, 5..5, true);
        search.replace(&ctx, id, &mut source);

        assert_eq!(source, "hit gap hit gap hit");
        assert_eq!(search.active_range(&ctx, id, &source), Some(8..11));
    }

    #[test]
    fn whole_words_only_applies_to_script_replace_all() {
        let ctx = egui::Context::default();
        let id = Id::unique("whole_script_replace");
        let mut source = "This hi high hi_there hi-there".to_string();
        let mut search = Search {
            query: "hi".into(),
            whole_words: true,
            replacement: "hello".into(),
            ..Default::default()
        };
        search.replace_all(&ctx, id, &mut source);
        assert_eq!(source, "This hello high hi_there hello-there");
        editing::undo(&ctx, id, &mut source, false);
        assert_eq!(source, "This hi high hi_there hi-there");
        // A closed search does not expose an active result.
        search.open = false;
        assert_eq!(search.active_range(&ctx, id, &source), None);
    }

    #[test]
    fn replace_all_is_one_undoable_unicode_edit_and_search_wraps_in_both_directions() {
        let ctx = egui::Context::default();
        let id = Id::unique("search_test");
        let mut source = "Été été ÉTÉ".to_owned();
        let mut search = Search {
            query: "été".into(),
            replacement: "あ".into(),
            insensitive: true,
            ..Default::default()
        };
        search.find(&ctx, id, &source);
        assert_eq!(
            editing::cursor(&ctx, id).as_sorted_char_range(),
            egui::text::CharIndex(0)..egui::text::CharIndex(3)
        );
        search.up = true;
        search.find(&ctx, id, &source);
        assert_eq!(
            editing::cursor(&ctx, id).as_sorted_char_range(),
            egui::text::CharIndex(8)..egui::text::CharIndex(11)
        );
        search.replace_all(&ctx, id, &mut source);
        assert_eq!(source, "あ あ あ");
        editing::undo(&ctx, id, &mut source, false);
        assert_eq!(source, "Été été ÉTÉ");
        editing::undo(&ctx, id, &mut source, true);
        assert_eq!(source, "あ あ あ");
    }

    #[test]
    fn hint_spans_split_on_backticks_and_fall_back_when_unmatched() {
        assert_eq!(hint_sections("a `x = 0` b"), vec![("a ", false), ("x = 0", true), (" b", false)]);
        assert_eq!(hint_sections("a `x b"), vec![("a `x b", false)]);
        assert_eq!(hint_sections("plain"), vec![("plain", false)]);
        assert_eq!(hint_sections("`x`"), vec![("x", true)]);
    }

    #[test]
    fn optimizations_page_runs_narrow_and_wide_without_changing_settings() {
        for (width, preprocessor) in [(320.0, true), (760.0, true), (760.0, false)] {
            let ctx = egui::Context::default();
            let p = crate::theme::Theme::default().palette();
            let mut prefs = Preferences::default();
            let mut settings = ScriptSettings {
                preprocessor,
                optimize_defaults: true,
                optimize_short_names: true,
                ..Default::default()
            };
            let before = settings.clone();
            let _output = crate::ui::login::test_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 900.0))),
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(width);
                    prefs.optimizations_page(ui, &p, &mut settings);
                },
            ));
            assert_eq!(
                settings, before,
                "drawing the page alone toggles nothing (width {width}, preprocessor {preprocessor})"
            );
        }
    }

    #[test]
    fn preferences_tabs_expose_their_labels_and_selection_to_accesskit() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let mut prefs = Preferences {
            open: true,
            ..Default::default()
        };
        let mut settings = ScriptSettings::default();
        let before = settings.clone();
        let tabs = |output: &egui::FullOutput| {
            let mut tabs: Vec<_> = output
                .platform_output
                .accesskit_update
                .as_ref()
                .map(|update| {
                    update
                        .nodes
                        .iter()
                        .filter(|(_, n)| n.role() == egui::accesskit::Role::Tab)
                        .map(|(_, n)| {
                            let center = n
                                .bounds()
                                .map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
                            (
                                n.label().unwrap_or_default().to_owned(),
                                n.toggled() == Some(egui::accesskit::Toggled::True),
                                center,
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            // the tree's node order is not the layout order: read the tabs
            // top to bottom, left to right, as they are drawn
            tabs.sort_by(|a, b| {
                let (ay, ax) = a.2.map_or((f32::MAX, f32::MAX), |c| (c.y, c.x));
                let (by, bx) = b.2.map_or((f32::MAX, f32::MAX), |c| (c.y, c.x));
                ay.total_cmp(&by).then(ax.total_cmp(&bx))
            });
            tabs
        };
        let mut frame = |events: Vec<egui::Event>| {
            crate::ui::login::test_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    prefs.show(ui.ctx(), &p, &mut settings);
                },
            ))
        };
        let mut output = frame(vec![]);
        for _ in 0..2 {
            output = frame(vec![]);
        }
        let shown = tabs(&output);
        let labels: Vec<&str> = shown.iter().map(|(label, _, _)| label.as_str()).collect();
        let wanted: Vec<&str> = PrefsPage::ALL.iter().map(|page| page.title()).collect();
        assert_eq!(labels, wanted, "every page tab keeps its label, in ALL order");
        let selected: Vec<bool> = shown.iter().map(|(_, sel, _)| *sel).collect();
        assert_eq!(selected, [true, false, false, false, false]);

        let Some((_, _, Some(pos))) = shown.iter().find(|(label, _, _)| *label == PrefsPage::Preprocessing.title()) else {
            panic!("the Preprocessing tab is shown");
        };
        let pos = *pos;
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos), press(true)]);
        frame(vec![press(false)]);
        output = frame(vec![]);
        assert_eq!(prefs.page, PrefsPage::Preprocessing);
        let shown = tabs(&output);
        let selected: Vec<bool> = shown.iter().map(|(_, sel, _)| *sel).collect();
        assert_eq!(selected, [false, false, true, false, false]);
        assert_eq!(settings, before, "switching pages alone changes no setting");
    }

    #[test]
    fn shortcut_rows_match_the_keys_the_editor_handles() {
        use crate::keybinds::{Binding, Input};
        let groups = shortcut_groups();
        let row = |label_key: &str| {
            groups
                .iter()
                .flat_map(|(_, _, rows)| rows.iter())
                .find(|(key, _)| *key == label_key)
                .map(|(_, bindings)| bindings.clone())
                .unwrap_or_default()
        };
        let key = |code: &str, ctrl: bool, shift: bool| Binding {
            input: Input::Key(code.to_owned()),
            ctrl,
            shift,
            alt: false,
        };
        assert_eq!(
            row("script-shortcuts-accept"),
            vec![key("Enter", false, false), key("Tab", false, false)]
        );
        assert_eq!(row("script-shortcuts-open"), vec![key("Space", true, false)]);
        assert_eq!(row("script-shortcuts-next"), vec![key("Tab", false, false)]);
        assert_eq!(row("script-shortcuts-prev"), vec![key("Tab", false, true)]);
        assert_eq!(
            row("script-shortcuts-line-comment"),
            vec![key("KeyK", true, false), key("Slash", true, false)]
        );
        assert_eq!(row("script-shortcuts-block-comment"), vec![key("KeyK", true, true)]);
        assert_eq!(row("script-shortcuts-undo"), vec![key("KeyZ", true, false)]);
        assert_eq!(row("script-shortcuts-redo"), vec![key("KeyY", true, false)]);
        assert_eq!(row("script-shortcuts-find"), vec![key("KeyF", true, false)]);
        assert_eq!(row("script-shortcuts-goto-line"), vec![key("KeyG", true, false)]);
        assert_eq!(
            row("script-shortcuts-definition"),
            vec![Binding {
                input: Input::Mouse("Left".to_owned()),
                ctrl: true,
                shift: false,
                alt: false,
            }]
        );
        assert_eq!(groups.len(), 4, "completion, snippets, editing, navigation");
    }
}
