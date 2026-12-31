// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterscriptedprefs.cpp, newview/llfloaterscriptedprefs.h
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLFloaterScriptEdPrefs / app_settings/settings.xml (Firestorm, LGPL 2.1).
//! Defaults follow Firestorm's options; color defaults follow Aurora's skin.

use crate::theme::Palette;
use egui::Color32;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColorRole {
    Text,
    Cursor,
    Background,
    Selection,
    Section,
    Type,
    Event,
    Comment,
    Function,
    String,
    Constant,
    Integer,
    Float,
    StringConstant,
    Compound,
    Control,
    Preprocessor,
    Variable,
}

impl ColorRole {
    pub const ALL: [Self; 18] = [
        Self::Text,
        Self::Cursor,
        Self::Background,
        Self::Selection,
        Self::Section,
        Self::Type,
        Self::Event,
        Self::Comment,
        Self::Function,
        Self::String,
        Self::Constant,
        Self::Integer,
        Self::Float,
        Self::StringConstant,
        Self::Compound,
        Self::Control,
        Self::Preprocessor,
        Self::Variable,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => aurora_i18n::tr!("script-color-text"),
            Self::Cursor => aurora_i18n::tr!("script-color-cursor"),
            Self::Background => aurora_i18n::tr!("script-color-background"),
            Self::Selection => aurora_i18n::tr!("script-color-selection"),
            Self::Section => aurora_i18n::tr!("script-color-section"),
            Self::Type => aurora_i18n::tr!("script-color-type"),
            Self::Event => aurora_i18n::tr!("script-color-event"),
            Self::Comment => aurora_i18n::tr!("script-color-comment"),
            Self::Function => aurora_i18n::tr!("script-color-function"),
            Self::String => aurora_i18n::tr!("script-color-string"),
            Self::Constant => aurora_i18n::tr!("script-color-constant"),
            Self::Integer => aurora_i18n::tr!("script-color-integer"),
            Self::Float => aurora_i18n::tr!("script-color-float"),
            Self::StringConstant => aurora_i18n::tr!("script-color-string-constant"),
            Self::Compound => aurora_i18n::tr!("script-color-compound"),
            Self::Control => aurora_i18n::tr!("script-color-control"),
            Self::Preprocessor => aurora_i18n::tr!("script-color-preprocessor"),
            Self::Variable => aurora_i18n::tr!("script-color-variable"),
        }
    }

    fn default_color(self, p: &Palette) -> Color32 {
        match self {
            Self::Text => p.ink,
            Self::Cursor | Self::Section | Self::Control | Self::Preprocessor => p.violet_light,
            Self::Background => p.field,
            Self::Selection => p.violet,
            Self::Type => p.rose,
            Self::Event => p.violet_pale,
            Self::Comment => p.muted,
            Self::Function => p.teal,
            Self::String | Self::StringConstant => p.success,
            Self::Constant | Self::Compound => p.amber,
            Self::Integer | Self::Float => p.warn,
            Self::Variable => p.indigo_light,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScriptSettings {
    pub colors: BTreeMap<ColorRole, [u8; 4]>,
    pub font_size: f32,
    /// Editor font family name; empty is the built-in monospace.
    pub editor_font_family: String,
    /// Spaces per tab stop in the script editor.
    pub tab_size: i32,
    pub completion_popup: bool,
    pub indent_guides: bool,
    pub change_bars: bool,
    pub highlight_word: bool,
    pub highlight_bracket: bool,
    pub highlight_current_line: bool,
    pub word_wrap: bool,
    /// Single window mode: every open script shares one editor window
    /// as document tabs; off, each script keeps its own window.
    pub single_window: bool,
    pub param_pills: bool,
    pub minimap: bool,
    pub minimap_width: u16,
    pub minimap_opacity: u8,
    pub search_prefer_left: bool,
    pub search_inline: bool,
    pub convert_tabs: bool,
    pub preprocessor: bool,
    /// Remove unused functions and globals from the uploaded script (the
    /// pass Firestorm's optimizer switch has always controlled).
    pub optimize: bool,
    /// Drop `= 0`-style initializers whose omission yields the same value.
    pub optimize_defaults: bool,
    /// Drop casts that provably cannot change the value.
    pub optimize_casts: bool,
    /// Replace never-reassigned globals by their constant value.
    pub optimize_const_globals: bool,
    /// Shorten user-defined names in the uploaded script.
    pub optimize_short_names: bool,
    /// Inline void helpers that are called exactly once.
    pub optimize_inline: bool,
    /// Fold constant expressions and remove dead branches.
    pub optimize_folding: bool,
    /// Replace never-reassigned locals by their value; drop dead locals.
    pub optimize_local_constants: bool,
    /// Rewrite `x = x + 1` on integers as `++x` (and the `- 1` form).
    pub optimize_increments: bool,
    /// Fold pure builtin calls whose arguments are constant.
    pub optimize_builtin_folds: bool,
    pub switches: bool,
    pub lazy_lists: bool,
    pub disk_includes: bool,
    pub include_directory: String,
    pub owner_say_debug: bool,
    pub recompile: bool,
    pub external_editor: String,
    pub help_follows_cursor: bool,
    /// ExternalWebsocketSyncEnable: the local server an outside editor
    /// connects to (`crate::editor_sync`). Off here where the Legacy Viewer
    /// has it on: a server open on the computer only when asked for (the
    /// human's decision of 2026-11-17).
    pub websocket_sync: bool,
    /// ExternalWebsocketSyncPort.
    pub websocket_port: u16,
    /// ExternalWebsocketForwardDebug: a followed script's run-time errors
    /// go to the editor.
    pub websocket_forward_debug: bool,
    /// The output console's height in points, as dragged; 0 keeps the
    /// default height.
    pub console_height: u16,
    pub local_history: bool,
    pub local_history_limit: u16,
}

/// ExternalWebsocketSyncPort's default.
pub const WEBSOCKET_PORT: u16 = 9020;
pub const MAX_HISTORY_REVISIONS: usize = 100;

/// Single window mode's default, shared by the settings and the
/// editors' own mirror of it: scripts open as tabs in one window.
pub(super) const SINGLE_WINDOW_DEFAULT: bool = true;

impl Default for ScriptSettings {
    fn default() -> Self {
        Self {
            colors: BTreeMap::new(),
            font_size: 13.0,
            editor_font_family: String::new(),
            tab_size: 4,
            completion_popup: true,
            indent_guides: true,
            change_bars: true,
            highlight_word: true,
            highlight_bracket: true,
            highlight_current_line: true,
            word_wrap: true,
            single_window: SINGLE_WINDOW_DEFAULT,
            param_pills: true,
            minimap: true,
            minimap_width: 60,
            minimap_opacity: 100,
            search_prefer_left: false,
            search_inline: false,
            convert_tabs: true,
            preprocessor: false,
            optimize: true,
            optimize_defaults: false,
            optimize_casts: false,
            optimize_const_globals: false,
            optimize_short_names: false,
            optimize_inline: false,
            optimize_folding: false,
            optimize_local_constants: false,
            optimize_increments: false,
            optimize_builtin_folds: false,
            switches: true,
            lazy_lists: true,
            disk_includes: false,
            include_directory: String::new(),
            owner_say_debug: false,
            recompile: false,
            external_editor: String::new(),
            help_follows_cursor: false,
            websocket_sync: false,
            websocket_port: WEBSOCKET_PORT,
            websocket_forward_debug: true,
            console_height: 0,
            local_history: true,
            local_history_limit: 50,
        }
    }
}

impl ScriptSettings {
    /// The tab width in columns, never below one.
    pub fn tab_width(&self) -> usize {
        self.tab_size.clamp(1, 8) as usize
    }

    /// The output console's height in points: the dragged one between
    /// its limits, or the default until it is first dragged.
    pub fn console_height_px(&self) -> f32 {
        if self.console_height == 0 {
            112.0
        } else {
            f32::from(self.console_height.clamp(48, 480))
        }
    }

    /// The editor's font: the chosen family at the chosen size (8–32).
    pub fn editor_font(&self, ctx: &egui::Context) -> egui::FontId {
        crate::ui::fonts::editor_font(ctx, &self.editor_font_family, self.font_size)
    }

    pub fn color(&self, role: ColorRole, p: &Palette) -> Color32 {
        self.colors.get(&role).map_or_else(
            || role.default_color(p),
            |c| Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_preferences_keep_firestorm_defaults_and_colors_roundtrip() {
        let mut settings: ScriptSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, ScriptSettings::default());
        assert!(settings.word_wrap);
        assert!(settings.param_pills, "parameter pills start on for existing profiles");
        assert!(!settings.search_prefer_left && !settings.search_inline);
        assert!(settings.convert_tabs && settings.optimize && settings.switches && settings.lazy_lists);
        // the newer optimization passes start off, so a profile written
        // before them keeps its current upload behavior
        assert!(
            !settings.optimize_defaults
                && !settings.optimize_casts
                && !settings.optimize_const_globals
                && !settings.optimize_short_names
                && !settings.optimize_inline
                && !settings.optimize_folding
                && !settings.optimize_local_constants
                && !settings.optimize_increments
                && !settings.optimize_builtin_folds
        );
        assert!(!settings.preprocessor && !settings.disk_includes && !settings.owner_say_debug && !settings.recompile);
        // the reading aids and completion start on, tab stops at four,
        // the built-in monospace until a family is picked
        assert!(
            settings.completion_popup
                && settings.indent_guides
                && settings.change_bars
                && settings.highlight_word
                && settings.highlight_bracket
                && settings.highlight_current_line
        );
        assert_eq!(settings.tab_width(), 4);
        assert!(settings.editor_font_family.is_empty());
        // the editor sync: off (stricter than the Legacy Viewer), port 9020,
        // run-time errors forwarded
        assert!(!settings.websocket_sync && settings.websocket_forward_debug);
        assert_eq!(settings.websocket_port, 9020);
        let p = crate::theme::Theme::default().palette();
        settings.colors.insert(ColorRole::Function, p.teal.to_srgba_unmultiplied());
        settings.preprocessor = true;
        settings.optimize_defaults = true;
        settings.optimize_casts = true;
        settings.optimize_const_globals = true;
        settings.optimize_short_names = true;
        settings.optimize_inline = true;
        settings.optimize_folding = true;
        settings.optimize_local_constants = true;
        settings.optimize_increments = true;
        settings.optimize_builtin_folds = true;
        settings.word_wrap = false;
        settings.search_prefer_left = true;
        settings.search_inline = true;
        let restored: ScriptSettings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored, settings);
        assert_eq!(restored.color(ColorRole::Function, &p), p.teal);
    }

    #[test]
    fn new_fields_round_trip_and_tab_size_clamps_when_read() {
        let settings = ScriptSettings {
            tab_size: 2,
            completion_popup: false,
            indent_guides: false,
            editor_font_family: "Fira Code".into(),
            ..ScriptSettings::default()
        };
        let restored: ScriptSettings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored, settings);
        assert_eq!(restored.tab_width(), 2);
        // whatever a settings file holds, the width read back is at least 1
        for held in [0, -3, i32::MIN] {
            let read: ScriptSettings = serde_json::from_str(&format!("{{\"tab_size\":{held}}}")).unwrap();
            assert_eq!(read.tab_width(), 1, "held {held}");
        }
        let read: ScriptSettings = serde_json::from_str("{\"tab_size\":8}").unwrap();
        assert_eq!(read.tab_width(), 8);
        let read: ScriptSettings = serde_json::from_str("{\"tab_size\":1000000}").unwrap();
        assert_eq!(read.tab_width(), 8, "the supported bound applies at the read boundary");
    }
}
