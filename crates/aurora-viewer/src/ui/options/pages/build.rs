// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llfloaterscriptedprefs.cpp,
//   newview/llfloaterscriptedprefs.h
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llpanelface.cpp, newview/llpanelface.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, build decimal precision)
//   [Firestorm] newview/app_settings/settings.xml,
//   newview/skins/default/xui/en/floater_build_options.xml,
//   newview/skins/default/xui/en/panel_preferences_firestorm.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Alexie Birman (patch provided, rez under land group)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Build, in three tabs, as Firestorm splits its own building
//! preferences (panel_preferences_firestorm.xml, "Build 1" and "Build 2"):
//!
//! - New objects: what a prim made with the Create tool starts as (size,
//!   phantom, physical, temporary, material, color, alpha, glow, full
//!   bright, shininess; the look and flags are given when the prim arrives,
//!   `build::new_defaults`), and the Create tool's own options.
//! - Selection and editing: the settings of the Build window's construction
//!   settings (its gear, `build/ui/layout.rs`): selection filters, editing,
//!   the distance limits of Firestorm's Build 1 tab (LimitSelectDistance,
//!   LimitDragDistance), the ruler (floater_build_options.xml) and the
//!   clicks on objects.
//! - Scripts: the script editor's settings (its own settings window,
//!   `ui/scripts/dialogs.rs`, after LLFloaterScriptEdPrefs and Firestorm's
//!   preprocessor and outside editor options), and the script rows of the
//!   Chat and Confirmations pages, borrowed.
//!
//! The rows edit the very settings those windows edit: a change in one
//! shows in the other at once. Working toggles that are not preferences
//! stay in the Build window only: Snap, "Edit linked parts", "Select face",
//! and "Select reflection probes", which the Second Life viewer and
//! Firestorm turn off at each start (SelectReflectionProbes, Persist=0).

use super::super::cx::{Cx, Nothing, field};
use super::super::{Page, SLIDER_W};
use crate::build::face_buttons::ModifierClick;
use crate::build::{CtrlRightClick, DISTANCE_LIMIT_RANGE, GIZMO_SCALE_RANGE};
use crate::ui::widgets;

/// The page's tabs after New objects, in the order of `pages::tabs`.
pub const EDITING_TAB: usize = 1;
pub const SCRIPTS_TAB: usize = 2;

pub fn page(cx: &mut Cx, tab: usize) {
    match tab {
        EDITING_TAB => editing(cx),
        SCRIPTS_TAB => scripts(cx),
        _ => new_objects(cx),
    }
}

fn new_objects(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-build-new-objects"), |cx| {
        cx.note(tr!("ui-options-build-new-objects-note"));
        // FSBuildPrefs_X/Y/Zsize: 0.01 to 10 m, as the Legacy spinners
        cx.keywords("FSBuildPrefs_Xsize FSBuildPrefs_Ysize FSBuildPrefs_Zsize").row(
            tr!("common-size"),
            tr!("ui-options-build-size-hint"),
            &field!(build.new_prim_size),
            |ui, s| {
                let mut changed = false;
                for v in &mut s.build.new_prim_size {
                    changed |= ui
                        .add(
                            egui::DragValue::new(v)
                                .range(0.01..=10.0)
                                .speed(0.05)
                                .max_decimals(3)
                                .custom_parser(aurora_i18n::parse_number),
                        )
                        .changed();
                }
                changed
            },
        );
        let materials = [
            (0u8, tr!("build-ui-features-stone")),
            (1, tr!("build-ui-features-metal")),
            (2, tr!("build-ui-features-glass")),
            (3, tr!("build-ui-features-wood")),
            (4, tr!("ui-options-build-flesh")),
            (5, tr!("build-ui-features-plastic")),
            (6, tr!("build-ui-features-rubber")),
        ];
        cx.keywords("FSBuildPrefs_Material")
            .combo(tr!("ui-options-build-material"), "", &field!(build.new_prim_material), &materials);
        cx.keywords("FSBuildPrefs_Physical")
            .toggle(tr!("ui-options-build-physical"), "", &field!(build.new_prim_physical));
        cx.keywords("FSBuildPrefs_Temporary")
            .toggle(tr!("ui-options-build-temporary"), "", &field!(build.new_prim_temporary));
        cx.keywords("FSBuildPrefs_Phantom")
            .toggle(tr!("build-ui-object-phantom"), "", &field!(build.new_prim_phantom));
    });
    cx.group(tr!("ui-options-build-new-faces"), |cx| {
        cx.keywords("FSBuildPrefs_Color")
            .color(tr!("common-color"), "", &field!(build.new_prim_color));
        cx.keywords("FSBuildPrefs_Alpha").slider_whole(
            tr!("build-ui-texture-transparency"),
            "",
            &field!(build.new_prim_transparency),
            0.0..=100.0,
            " %",
        );
        cx.keywords("FSBuildPrefs_Glow")
            .slider(tr!("build-ui-texture-glow"), "", &field!(build.new_prim_glow), 0.0..=1.0, "");
        cx.keywords("FSBuildPrefs_FullBright")
            .toggle(tr!("build-ui-texture-fullbright"), "", &field!(build.new_prim_fullbright));
        let shines = [
            (0u8, tr!("common-none-2")),
            (1, tr!("build-ui-texture-low")),
            (2, tr!("common-medium")),
            (3, tr!("build-ui-texture-high")),
        ];
        cx.keywords("FSBuildPrefs_Shiny")
            .combo(tr!("build-ui-texture-shininess"), "", &field!(build.new_prim_shiny), &shines);
    });
    // The Create tool's own options (build/ui/tools.rs): CreateToolKeepSelected,
    // and the Aurora style's Create window opening and closing with the main
    // one (build/tool_windows.rs), which the Legacy style does not have.
    cx.group(tr!("ui-options-build-create-tool"), |cx| {
        cx.keywords("CreateToolKeepSelected").toggle(
            tr!("build-create-keep-creating"),
            tr!("ui-options-build-keep-creating-hint"),
            &field!(build.keep_tool),
        );
        let legacy = cx.s.build.legacy_window;
        cx.greyed(legacy);
        cx.toggle(
            tr!("build-create-open-build-too"),
            tr!("ui-options-build-create-opens-build-hint"),
            &field!(build.create_opens_main),
        );
        cx.toggle(
            tr!("build-create-close-with-build"),
            tr!("ui-options-build-create-closes-hint"),
            &field!(build.create_closes_with_main),
        );
    });
    // the import window's way in for files (human request, 2026-12-05):
    // its own buttons, or the floating import bar alone
    cx.group(tr!("ui-options-build-uploads"), |cx| {
        cx.keywords("upload import floating bar add files folder").toggle(
            tr!("ui-options-build-import-bar"),
            tr!("ui-options-build-import-bar-hint"),
            &field!(imports.use_import_bar),
        );
    });
}

fn editing(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-build-selection"), |cx| {
        cx.keywords("SelectOwnedOnly")
            .toggle(tr!("build-compact-owned-only"), "", &field!(build.select_owned_only));
        cx.keywords("SelectMovableOnly")
            .toggle(tr!("build-compact-movable-only"), "", &field!(build.select_movable_only));
        cx.keywords("RectangleSelectInclusive")
            .toggle(tr!("build-compact-surrounding"), "", &field!(build.select_surrounding));
        cx.keywords("RenderHighlightSelections")
            .toggle(tr!("build-compact-highlight"), "", &field!(build.show_highlight));
        cx.toggle(
            tr!("build-show-detailed-selection"),
            tr!("build-show-detailed-selection-tip"),
            &field!(build.show_detailed_selection),
        );
        cx.toggle(
            tr!("build-occlude-selection"),
            tr!("build-occlude-selection-tip"),
            &field!(build.occlude_selection),
        );
        // ShowSelectionBeam (on); EffectColor of Preferences › Colors
        cx.keywords("ShowSelectionBeam beam").toggle(
            tr!("ui-options-build-show-beams"),
            tr!("ui-options-build-show-beams-hint"),
            &field!(beams.show),
        );
        cx.keywords("EffectColor beam").color(
            tr!("ui-options-build-beam-color"),
            tr!("ui-options-build-beam-color-hint"),
            &field!(beams.color),
        );
        // LimitSelectDistance and MaxSelectDistance (Build 1 preferences)
        cx.keywords("LimitSelectDistance").toggle(
            tr!("ui-options-build-limit-select"),
            tr!("ui-options-build-limit-select-hint"),
            &field!(build.limit_select_distance),
        );
        let off = !cx.s.build.limit_select_distance;
        cx.subs(off, |cx| {
            cx.keywords("MaxSelectDistance").row(
                tr!("ui-options-build-max-distance"),
                "",
                &field!(build.max_select_distance),
                |ui, s| distance(ui, &mut s.build.max_select_distance),
            );
        });
    });
    cx.group(tr!("ui-options-build-editing"), |cx| {
        // LLPanelFace::updateUI's tab choice (build/material_preview.rs)
        cx.keywords("PBR Blinn-Phong texture material").toggle(
            tr!("ui-options-build-auto-material-tab"),
            tr!("ui-options-build-auto-material-tab-hint"),
            &field!(build.auto_material_tab),
        );
        cx.keywords("FSBuildPrefs_ActualRoot")
            .toggle(tr!("build-compact-root-axis"), "", &field!(build.actual_root));
        cx.keywords("ScaleUniform")
            .toggle(tr!("build-compact-both-sides"), "", &field!(build.scale_uniform));
        cx.keywords("ScaleStretchTextures")
            .toggle(tr!("build-compact-stretch-textures"), "", &field!(build.scale_stretch_textures));
        cx.toggle(tr!("build-ui-tools-follow-edit-object"), "", &field!(build.follow_edit_object));
        cx.toggle(tr!("build-wheel-on-hover"), "", &field!(build.wheel_on_hover));
        cx.keywords("RezUnderLandGroup")
            .toggle(tr!("rez-under-land-group"), "", &field!(build.rez_under_land_group));
        // Aurora: the edit handles' size, in percent of the Second Life viewer's
        // fixed screen sizes (#1328), by tens as in the Build window
        cx.row(tr!("ui-options-build-handle-size"), "", &field!(build.gizmo_scale), |ui, s| {
            let range = GIZMO_SCALE_RANGE;
            let mut percent = (s.build.gizmo_scale() * 100.0).round();
            ui.spacing_mut().slider_width = SLIDER_W;
            let changed = ui
                .add(widgets::restricted_number(
                    egui::Slider::new(&mut percent, range.start() * 100.0..=range.end() * 100.0)
                        .suffix(" %")
                        .custom_parser(aurora_i18n::parse_number)
                        .fixed_decimals(0)
                        .step_by(10.0)
                        .trailing_fill(true),
                    widgets::TextPolicy::Decimal,
                ))
                .changed();
            if changed {
                s.build.gizmo_scale = percent / 100.0;
            }
            changed
        });
        // LimitDragDistance and MaxDragDistance (Build 1 preferences)
        cx.keywords("LimitDragDistance").toggle(
            tr!("ui-options-build-limit-drag"),
            tr!("ui-options-build-limit-drag-hint"),
            &field!(build.limit_drag_distance),
        );
        let off = !cx.s.build.limit_drag_distance;
        cx.subs(off, |cx| {
            cx.keywords("MaxDragDistance").row(
                tr!("ui-options-build-max-distance"),
                "",
                &field!(build.max_drag_distance),
                |ui, s| distance(ui, &mut s.build.max_drag_distance),
            );
        });
    });
    // floater_build_options.xml, as the Build window's ruler settings
    // (build/ui/floaters.rs, ruler_controls)
    cx.group(tr!("build-layout-ruler"), |cx| {
        cx.keywords("GridResolution")
            .row(tr!("build-ui-floaters-unit-meters"), "", &field!(build.grid_resolution), |ui, s| {
                number(ui, &mut s.build.grid_resolution, 0.01..=5.0, 0.01, 3)
            });
        cx.keywords("GridDrawSize").row(
            tr!("build-ui-floaters-intersections-up-to-meters"),
            "",
            &field!(build.grid_draw_size),
            |ui, s| number(ui, &mut s.build.grid_draw_size, 1.0..=50.0, 0.5, 1),
        );
        cx.keywords("RotationStep")
            .row(tr!("build-ui-floaters-angle-degrees"), "", &field!(build.rotation_step), |ui, s| {
                number(ui, &mut s.build.rotation_step, 0.01..=359.99, 0.1, 2)
            });
        cx.keywords("FSBuildToolDecimalPrecision").slider(
            tr!("build-ui-floaters-decimal-precision"),
            tr!("ui-options-build-decimal-precision-hint"),
            &field!(build.decimal_precision),
            0..=7,
            "",
        );
        cx.keywords("GridSubUnit").toggle(
            tr!("build-ui-floaters-show-intermediate-tick-marks"),
            "",
            &field!(build.grid_sub_unit),
        );
        cx.keywords("GridOpacity").slider_step(
            tr!("ui-options-build-ruler-opacity"),
            "",
            &field!(build.grid_opacity),
            0.0..=1.0,
            0.05,
            "",
        );
    });
    // what Shift+click, Ctrl+click and Ctrl+right-click do (build/ui/floaters.rs,
    // click_controls)
    cx.group(tr!("build-layout-clicks"), |cx| {
        cx.note(tr!("build-ui-floaters-clicks-hint"));
        let clicks = [
            (ModifierClick::Object, tr!("build-ui-floaters-click-object")),
            (ModifierClick::Face, tr!("build-ui-floaters-click-face")),
        ];
        cx.combo(tr!("build-ui-floaters-shift-click"), "", &field!(build.shift_click), &clicks);
        cx.combo(tr!("build-ui-floaters-ctrl-click"), "", &field!(build.ctrl_click), &clicks);
        let right = [
            (CtrlRightClick::Menu, tr!("build-ui-floaters-right-click-menu")),
            (CtrlRightClick::Edit, tr!("build-ui-floaters-right-click-edit")),
        ];
        cx.combo(
            tr!("build-ui-floaters-ctrl-right-click"),
            "",
            &field!(build.ctrl_right_click),
            &right,
        );
        cx.toggle(tr!("build-ui-floaters-double-click-linked"), "", &field!(build.double_click_linked));
    });
}

fn scripts(cx: &mut Cx) {
    use aurora_i18n::tr;
    // the script editor's settings window (ui/scripts/dialogs.rs,
    // Preferences::show); its colors stay there, with their preview
    cx.group(tr!("ui-options-scripts-editor"), |cx| {
        cx.note(tr!("ui-options-scripts-colors-note"));
        cx.slider_whole(
            tr!("script-preferences-font-size"),
            "",
            &field!(script_editor.font_size),
            8.0..=32.0,
            "",
        );
        cx.toggle(tr!("script-preferences-word-wrap"), "", &field!(script_editor.word_wrap));
        cx.toggle(tr!("script-preferences-convert-tabs"), "", &field!(script_editor.convert_tabs));
        cx.toggle(tr!("script-preferences-search-left"), "", &field!(script_editor.search_prefer_left));
        cx.toggle(tr!("script-preferences-search-inline"), "", &field!(script_editor.search_inline));
        cx.toggle(
            tr!("ui-options-scripts-help-follows"),
            "",
            &field!(script_editor.help_follows_cursor),
        );
        cx.toggle(tr!("script-preferences-owner-say"), "", &field!(script_editor.owner_say_debug));
        cx.toggle(tr!("script-preferences-recompile"), "", &field!(script_editor.recompile));
    });
    cx.group(tr!("script-history-title"), |cx| {
        cx.toggle(
            tr!("script-history-keep"),
            tr!("script-history-keep-hint-owned"),
            &field!(script_editor.local_history),
        );
        let disabled = !cx.s.script_editor.local_history;
        cx.subs(disabled, |cx| {
            cx.row(
                tr!("script-history-limit"),
                tr!("script-history-limit-hint"),
                &field!(script_editor.local_history_limit),
                |ui, s| {
                    ui.add(
                        egui::DragValue::new(&mut s.script_editor.local_history_limit)
                            .range(1..=crate::ui::scripts::settings::MAX_HISTORY_REVISIONS as u16),
                    )
                    .changed()
                },
            );
        });
        let p = cx.p;
        cx.link_as("script_editor.clear_local_history")
            .row_with(tr!("script-history-clear"), "", &Nothing, |ui, _, st, result| {
                if widgets::action_button_if(
                    ui,
                    &p,
                    "trash-filled",
                    tr!("common-delete-2"),
                    widgets::ActionKind::FlatDanger,
                    egui::Vec2::ZERO,
                    st.script_history_available,
                )
                .clicked()
                {
                    result.request_clear_script_history = true;
                }
                false
            });
    });
    // Firestorm's LSL preprocessor (_NACL_LSLPreprocessor and its options)
    cx.group(tr!("ui-options-scripts-preprocessor"), |cx| {
        cx.keywords("_NACL_LSLPreprocessor")
            .toggle(tr!("script-preferences-preprocessor"), "", &field!(script_editor.preprocessor));
        let off = !cx.s.script_editor.preprocessor;
        cx.subs(off, |cx| {
            cx.keywords("_NACL_PreProcLSLOptimizer")
                .toggle(tr!("script-opt-unused"), "", &field!(script_editor.optimize));
            cx.toggle(
                tr!("script-opt-defaults"),
                tr!("script-opt-defaults-hint"),
                &field!(script_editor.optimize_defaults),
            );
            cx.toggle(
                tr!("script-opt-casts"),
                tr!("script-opt-casts-hint"),
                &field!(script_editor.optimize_casts),
            );
            cx.toggle(
                tr!("script-opt-const-globals"),
                tr!("script-opt-const-globals-hint"),
                &field!(script_editor.optimize_const_globals),
            );
            cx.toggle(
                tr!("script-opt-short-names"),
                tr!("script-opt-short-names-hint"),
                &field!(script_editor.optimize_short_names),
            );
            cx.toggle(
                tr!("script-opt-inline"),
                tr!("script-opt-inline-hint"),
                &field!(script_editor.optimize_inline),
            );
            cx.toggle(
                tr!("script-opt-folding"),
                tr!("script-opt-folding-hint"),
                &field!(script_editor.optimize_folding),
            );
            cx.toggle(
                tr!("script-opt-local-constants"),
                tr!("script-opt-local-constants-hint"),
                &field!(script_editor.optimize_local_constants),
            );
            cx.toggle(
                tr!("script-opt-increments"),
                tr!("script-opt-increments-hint"),
                &field!(script_editor.optimize_increments),
            );
            cx.toggle(
                tr!("script-opt-builtins"),
                tr!("script-opt-builtins-hint"),
                &field!(script_editor.optimize_builtin_folds),
            );
            cx.keywords("_NACL_PreProcLSLSwitch")
                .toggle(tr!("script-preferences-switches"), "", &field!(script_editor.switches));
            cx.keywords("_NACL_PreProcLSLLazyLists")
                .toggle(tr!("script-preferences-lazy-lists"), "", &field!(script_editor.lazy_lists));
            cx.keywords("_NACL_PreProcEnableHDDInclude").toggle(
                tr!("script-preferences-disk-includes"),
                "",
                &field!(script_editor.disk_includes),
            );
            let off = !cx.s.script_editor.disk_includes;
            cx.subs(off, |cx| {
                cx.keywords("_NACL_PreProcHDDIncludeLocation").row(
                    tr!("script-preferences-include-path"),
                    "",
                    &field!(script_editor.include_directory),
                    |ui, s| text(ui, &mut s.script_editor.include_directory),
                );
            });
        });
    });
    // ExternalEditor, and LLScriptEditorWSServer's settings
    // (floater_scripting_settings.xml; crate::editor_sync reads them each frame)
    cx.group(tr!("ui-options-scripts-external-editor"), |cx| {
        cx.keywords("ExternalEditor").row(
            tr!("script-preferences-external"),
            tr!("script-preferences-external-hint"),
            &field!(script_editor.external_editor),
            |ui, s| text(ui, &mut s.script_editor.external_editor),
        );
        cx.keywords("ExternalWebsocketSyncEnable").toggle(
            tr!("script-preferences-websocket"),
            tr!("script-preferences-websocket-hint"),
            &field!(script_editor.websocket_sync),
        );
        let off = !cx.s.script_editor.websocket_sync;
        cx.subs(off, |cx| {
            cx.keywords("ExternalWebsocketSyncPort").row(
                tr!("script-preferences-websocket-port"),
                "",
                &field!(script_editor.websocket_port),
                |ui, s| {
                    ui.add(
                        egui::DragValue::new(&mut s.script_editor.websocket_port)
                            .range(1024..=u16::MAX)
                            .custom_parser(aurora_i18n::parse_number),
                    )
                    .changed()
                },
            );
            cx.keywords("ExternalWebsocketForwardDebug").toggle(
                tr!("script-preferences-websocket-debug"),
                "",
                &field!(script_editor.websocket_forward_debug),
            );
        });
    });
    // the script rows of other pages, where they keep their search, reset
    // and modified dot
    cx.group(tr!("ui-options-scripts-messages"), |cx| {
        cx.borrow(
            Page::Chat,
            0,
            &["script_errors_in_chat", "script_errors_to_channel", "script_errors_channel"],
        );
        cx.borrow(Page::Chat, 1, &["script_dialog_limit"]);
        cx.borrow(Page::Confirmations, 0, &["script_count_alert", "script_count_threshold"]);
    });
}

/// A distance limit in metres, as Firestorm's spinners: 0.001 to
/// 1024 m, three decimals (panel_preferences_firestorm.xml).
fn distance(ui: &mut egui::Ui, v: &mut f32) -> bool {
    ui.add(
        egui::DragValue::new(v)
            .range(DISTANCE_LIMIT_RANGE)
            .speed(0.5)
            .max_decimals(3)
            .suffix(" m")
            .custom_parser(aurora_i18n::parse_number),
    )
    .changed()
}

/// A number of the ruler, its range and decimals those of the Build window.
fn number(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, speed: f64, decimals: usize) -> bool {
    ui.add(
        egui::DragValue::new(v)
            .range(range)
            .speed(speed)
            .max_decimals(decimals)
            .custom_parser(aurora_i18n::parse_number),
    )
    .changed()
}

/// A folder or a command line.
fn text(ui: &mut egui::Ui, v: &mut String) -> bool {
    ui.add(egui::TextEdit::singleline(v).desired_width(SLIDER_W + 60.0).char_limit(4096))
        .changed()
}
