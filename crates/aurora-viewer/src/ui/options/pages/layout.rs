// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llhudtext.cpp, newview/llhudtext.h, llui/llfloater.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by minerjr (FS:minerjr, floating text background), Hecklezz
//     (FS:TJ, hidden help buttons) and Ansariel Hiller (FS:Ansariel, floating
//     text fading)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Layout: the bars and the windows (panel_preferences_UI.xml
//! and Aurora's islands), the hover tips of the world ("Hover Tips":
//! ShowHoverTips and what it enables) and what opens at startup.

use super::super::cx::{Custom, Cx, LinkPart, Nothing, field, fields};
use crate::settings::Settings;
use crate::ui::widgets::title_buttons::{self as tb, Edit};

pub fn page(cx: &mut Cx, tab: usize) {
    use aurora_i18n::tr;
    match tab {
        0 => {
            cx.group(tr!("ui-options-bars"), |cx| {
                // the bars' own scale, beside the windows' (the zoom keys
                // move both); applied each frame like the windows'
                cx.wide().row_with(
                    tr!("ui-options-bar-scale"),
                    tr!("ui-options-bar-scale-help"),
                    &field!(bar_scale),
                    |ui, s, st, r| {
                        r.ui_scale_changed |= st.bar_scale.show_bars(ui, &mut s.bar_scale);
                        false
                    },
                );
                cx.toggle(tr!("bug-toolbar"), tr!("bug-toolbar-help"), &field!(show_bug_report));
                // the Legacy Viewer's Stand / Stop flying panel
                cx.toggle(
                    tr!("ui-options-stand-fly-panel"),
                    tr!("ui-options-stand-fly-panel-help"),
                    &field!(show_stand_fly_panel),
                );
                // the place island of the Aurora bars (also in its right-click menu)
                cx.toggle(
                    tr!("ui-options-place-bar-stretch"),
                    tr!("ui-options-place-bar-stretch-help"),
                    &field!(place_bar_stretch),
                );
                cx.toggle(
                    tr!("ui-options-place-bar-rights-text"),
                    tr!("ui-options-place-bar-rights-text-help"),
                    &field!(place_bar_rights_text),
                );
                // also in the favourites' own menus
                use crate::settings::FavoritesAccess;
                cx.choice(
                    tr!("ui-options-favorites-access"),
                    tr!("ui-options-favorites-access-help"),
                    &field!(favorites_access),
                    &[
                        (FavoritesAccess::Menu, tr!("favorites-access-menu"), false),
                        (FavoritesAccess::Row, tr!("favorites-access-row"), false),
                        (FavoritesAccess::Dock, tr!("favorites-access-dock"), false),
                    ],
                );
                // also in the system island's right click
                cx.toggle(
                    tr!("ui-options-traffic-indicator"),
                    tr!("ui-options-traffic-indicator-help"),
                    &field!(show_net_stats),
                );
                // panel_preferences_UI.xml "Show currency balance"; also the
                // balance's right click and the account island's
                cx.toggle(
                    tr!("ui-options-show-balance"),
                    tr!("ui-options-show-balance-help"),
                    &field!(show_balance),
                );
                // the island dock's tray: windows without a button of their own
                cx.toggle(
                    tr!("ui-options-window-tray"),
                    tr!("ui-options-window-tray-help"),
                    &field!(window_tray),
                );
                cx.greyed(!cx.s.window_tray);
                cx.toggle(
                    tr!("ui-options-group-tray-windows"),
                    tr!("ui-options-group-tray-windows-help"),
                    &field!(group_tray_windows),
                );
                cx.toggle(
                    tr!("ui-options-minimize-into-toolbar"),
                    tr!("ui-options-minimize-into-toolbar-help"),
                    &field!(minimize_into_toolbar),
                );
                cx.toggle(
                    tr!("ui-options-window-previews"),
                    tr!("ui-options-window-button-previews-help"),
                    &field!(show_window_previews),
                );
                cx.greyed(false);
                // the L$ received and spent under it (#2675), each on its
                // own; also the balance's right click and the account island's
                cx.toggle(
                    tr!("ui-options-balance-received"),
                    tr!("ui-options-balance-received-hint"),
                    &field!(balance_shows_received),
                );
                cx.toggle(
                    tr!("ui-options-balance-spent"),
                    tr!("ui-options-balance-spent-hint"),
                    &field!(balance_shows_spent),
                );
                // also a left click on the clock, and the island's right click
                use crate::settings::ClockZone;
                cx.choice(
                    tr!("ui-options-clock-zone"),
                    tr!("ui-options-clock-zone-help"),
                    &field!(system_island.clock_zone),
                    &[
                        (ClockZone::Slt, tr!("ui-options-clock-zone-slt"), false),
                        (ClockZone::Local, tr!("ui-options-clock-zone-local"), false),
                    ],
                );
                cx.toggle(
                    tr!("ui-options-clock-seconds"),
                    tr!("ui-options-clock-seconds-help"),
                    &field!(system_island.clock_seconds),
                );
                use crate::settings::ClockFormat;
                cx.choice(
                    tr!("ui-options-clock-format"),
                    tr!("ui-options-clock-format-help"),
                    &field!(system_island.clock_format),
                    &[
                        (ClockFormat::Auto, tr!("ui-options-clock-format-auto"), false),
                        (ClockFormat::H12, tr!("ui-options-clock-format-12"), false),
                        (ClockFormat::H24, tr!("ui-options-clock-format-24"), false),
                    ],
                );
            });
            cx.group(tr!("common-windows"), |cx| {
                // the interface's zoom has its own path, each frame
                cx.wide().row_with(
                    tr!("ui-options-window-scale"),
                    tr!("ui-options-window-scale-help"),
                    &field!(ui_scale),
                    |ui, s, st, r| {
                        r.ui_scale_changed |= st.interface_scale.show(ui, &mut s.ui_scale);
                        false
                    },
                );
                cx.toggle(
                    tr!("ui-options-snap-windows"),
                    tr!("ui-options-snap-windows-zones-help"),
                    &field!(snap_windows),
                );
                cx.toggle(
                    tr!("ui-options-display-recovery"),
                    tr!("ui-options-display-recovery-help"),
                    &field!(window_display_recovery),
                );
                let p = cx.p;
                cx.row(
                    tr!("ui-options-windows-stop-at-edges"),
                    tr!("ui-options-windows-stop-at-edges-help"),
                    &fields!(windows_stop_left, windows_stop_right, windows_stop_bottom),
                    |ui, s| {
                        use crate::ui::widgets::checkbox;
                        checkbox(ui, &p, &mut s.windows_stop_left, tr!("ui-options-edge-left")).changed()
                            | checkbox(ui, &p, &mut s.windows_stop_right, tr!("ui-options-edge-right")).changed()
                            | checkbox(ui, &p, &mut s.windows_stop_bottom, tr!("ui-options-edge-bottom")).changed()
                    },
                );
                cx.toggle(
                    tr!("ui-options-windows-tear-off"),
                    tr!("ui-options-windows-tear-off-help"),
                    &field!(windows_tear_off),
                );
                // not a setting: the windows' layout (ui_layout.ron), which
                // "Reset everything…" also forgets with every setting
                cx.link_as("layout.reset_windows").row_with(
                    tr!("ui-options-reset-windows"),
                    tr!("ui-options-reset-windows-help"),
                    &Nothing,
                    |ui, _, st, _| {
                        use crate::ui::widgets::{ActionKind, action_button};
                        let button = action_button(
                            ui,
                            &p,
                            "restore",
                            tr!("ui-options-reset-windows-button"),
                            ActionKind::Flat,
                            egui::Vec2::new(0.0, 26.0),
                        );
                        if button.clicked() {
                            st.confirm_reset = Some(super::super::ResetAsk::Windows);
                        }
                        false
                    },
                );
                cx.combo(
                    tr!("ui-options-context-menu"),
                    tr!("ui-options-context-menu-help"),
                    &field!(use_pie_menu),
                    &[(false, tr!("ui-options-list-menu")), (true, tr!("ui-options-pie-menu"))],
                );
                cx.toggle(
                    tr!("ui-options-loading-backdrop"),
                    tr!("ui-options-loading-and-teleport-screens-show-your-last-view-blurred"),
                    &field!(loading_backdrop),
                );
                // panel_preferences_UI.xml "Use stand-alone windows for:"
                cx.toggle(
                    tr!("ui-options-landmarks-and-place-profiles"),
                    tr!("ui-options-separate-windows-for-landmarks-teleport-history-details-place-profiles"),
                    &field!(standalone_place_details),
                );
            });
            title_bars(cx);
        }
        1 => {
            cx.group(tr!("ui-options-hover-tips"), |cx| {
                cx.toggle(
                    tr!("ui-options-hover-tips-show"),
                    tr!("ui-options-hover-tips-show-help"),
                    &field!(hover_tips.enabled),
                );
                // the one exception to the main switch (#2475): it only acts
                // while world tooltips are off, so it is greyed while they are on
                cx.greyed(cx.s.hover_tips.enabled);
                cx.toggle(
                    tr!("ui-options-hover-tips-avatars"),
                    tr!("ui-options-hover-tips-avatars-help"),
                    &field!(hover_tips.avatars),
                );
                // form, group titles and delay serve the avatar-only tips too
                let any = crate::hover_tips::any_enabled(&cx.s.hover_tips);
                cx.greyed(!any);
                use crate::settings::HoverTipForm;
                let forms = [tr!("hover-tips-bubble"), tr!("hover-tips-card"), tr!("hover-tips-readout")];
                let choices: Vec<(HoverTipForm, &str, bool)> = HoverTipForm::ALL.iter().zip(forms).map(|(f, l)| (*f, l, true)).collect();
                cx.choice(
                    tr!("ui-options-hover-tips-form"),
                    tr!("ui-options-hover-tips-form-help"),
                    &field!(hover_tips.form),
                    &choices,
                );
                cx.greyed(!cx.s.hover_tips.enabled);
                cx.choice(
                    tr!("ui-options-hover-tips-objects"),
                    tr!("ui-options-hover-tips-objects-help"),
                    &field!(hover_tips.all_objects),
                    &[
                        (false, tr!("ui-options-hover-tips-interactive"), true),
                        (true, tr!("ui-options-hover-tips-all"), true),
                    ],
                );
                cx.toggle(
                    tr!("ui-options-hover-tips-land"),
                    tr!("ui-options-hover-tips-land-help"),
                    &field!(hover_tips.land),
                );
                cx.greyed(!any);
                cx.toggle(tr!("ui-options-hover-tips-group-titles"), "", &field!(hover_tips.group_titles));
                cx.slider(
                    tr!("ui-options-hover-tips-delay"),
                    "",
                    &field!(hover_tips.delay),
                    0.0..=crate::settings::MAX_HOVER_TIP_DELAY,
                    " s",
                );
            });
            floating_text(cx);
        }
        _ => cx.group(tr!("ui-options-at-startup"), |cx| {
            cx.toggle(tr!("ui-options-conversations-at-startup"), "", &field!(show_chat));
            cx.toggle(tr!("ui-options-performance-at-startup"), "", &field!(show_perf));
            cx.toggle(tr!("ui-options-mini-map-at-startup"), "", &field!(show_minimap));
        }),
    }
}

/// The objects' floating texts (llSetText): the Legacy Viewer's options of
/// panel_preferences_UI.xml (FSHudTextFadeDistance, FSHudTextFadeRange,
/// FSHudTextUseHoverHighlight, FSHudTextShowBackground) and
/// panel_preferences_colors.xml (FSHudTextBackgroundOpacity), with its
/// ranges. They sit by the hover tips, as in its 3D World tab.
fn floating_text(cx: &mut Cx) {
    use crate::settings::FloatingTextBackground as Bg;
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-floating-text"), |cx| {
        cx.slider(
            tr!("ui-options-floating-text-fade-distance"),
            tr!("ui-options-floating-text-fade-distance-help"),
            &field!(floating_text_fade_distance),
            0.0..=64.0,
            " m",
        );
        cx.slider(
            tr!("ui-options-floating-text-fade-range"),
            tr!("ui-options-floating-text-fade-range-help"),
            &field!(floating_text_fade_range),
            0.25..=32.0,
            " m",
        );
        cx.toggle(
            tr!("ui-options-floating-text-highlight"),
            tr!("ui-options-floating-text-highlight-help"),
            &field!(floating_text_hover_highlight),
        );
        // the hovered object's background needs the highlight (LLHUDText::renderText)
        let why = (!cx.s.floating_text_hover_highlight).then(|| tr!("ui-options-floating-text-background-hovered-why"));
        cx.combo_blocked(
            tr!("ui-options-floating-text-background"),
            tr!("ui-options-floating-text-background-help"),
            &field!(floating_text_background),
            &[
                (Bg::Off, tr!("ui-options-floating-text-background-off"), None),
                (Bg::Hovered, tr!("ui-options-floating-text-background-hovered"), why),
                (Bg::All, tr!("ui-options-floating-text-background-all"), None),
            ],
        );
        let off = cx.s.floating_text_background == Bg::Off;
        cx.subs(off, |cx| {
            cx.slider(
                tr!("ui-options-floating-text-background-opacity"),
                "",
                &field!(floating_text_background_opacity),
                0.0..=1.0,
                "",
            );
        });
    });
}

/// The buttons of the windows' title bars (`title_buttons`): every
/// window's, then the kinds of window with a choice of their own, made from
/// a title bar's right-click menu. Firestorm hides the help button alone,
/// for every window (FSHideHelpButtons, a debug setting, off; read in
/// LLFloater::initFloater, llfloater.cpp).
fn title_bars(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-title-bars"), |cx| {
        let p = cx.p;
        cx.note(tr!("ui-options-title-bars-note"));
        // every row here shares the one setting path: each takes a link of
        // its own
        cx.link_as("title_buttons.sample").row(
            tr!("ui-options-title-bars-sample"),
            tr!("ui-options-title-bars-sample-hint"),
            &Nothing,
            |ui, s| {
                crate::ui::widgets::title_bar_sample(ui, &p, &s.title_buttons);
                false
            },
        );
        // on: every change from a title bar is every window's, the kinds'
        // own choices below wait
        let sync = Custom {
            path: "title_buttons",
            modified: |s: &Settings, d: &Settings| s.title_buttons.sync != d.title_buttons.sync,
            reset: |s: &mut Settings, d: &Settings| {
                s.title_buttons.apply(Edit::Sync {
                    on: d.title_buttons.sync,
                    from: None,
                })
            },
        };
        cx.link_as("title_buttons.sync").row(
            tr!("ui-title-buttons-sync"),
            tr!("ui-options-title-bars-sync-hint"),
            &sync,
            |ui, s| {
                let mut on = s.title_buttons.sync;
                let changed = super::super::toggle(ui, &p, &mut on);
                if changed {
                    s.title_buttons.apply(Edit::Sync { on, from: None });
                }
                changed
            },
        );
        let seen = tb::seen();
        // every window: the buttons that can be hidden (a window's own
        // always stay)
        let buttons: Vec<(String, String)> = tb::KNOWN.iter().map(|k| (k.key.to_owned(), (k.label)().to_owned())).collect();
        for (key, label) in &buttons {
            let (k1, k2, k3) = (key.clone(), key.clone(), key.clone());
            let track = Custom {
                path: "title_buttons",
                modified: move |s: &Settings, d: &Settings| s.title_buttons.shown_all(&k1) != d.title_buttons.shown_all(&k1),
                reset: move |s: &mut Settings, _: &Settings| {
                    s.title_buttons.apply(Edit::All {
                        key: k2.clone(),
                        shown: true,
                    })
                },
            };
            cx.link_as(format_args!("title_buttons.all.{}", LinkPart(key))).row(
                label,
                tr!("ui-options-title-bars-button-hint"),
                &track,
                |ui, s| {
                    let mut on = s.title_buttons.shown_all(&k3);
                    let changed = super::super::toggle(ui, &p, &mut on);
                    if changed {
                        s.title_buttons.apply(Edit::All {
                            key: k3.clone(),
                            shown: on,
                        });
                    }
                    changed
                },
            );
        }
        // the kinds of window with a choice of their own (of a button that
        // can be hidden: an earlier test build's keys are kept, not listed)
        let known = |key: &str| tb::KNOWN.iter().any(|k| k.key == key);
        let kinds: Vec<String> =
            cx.s.title_buttons
                .windows
                .iter()
                .filter(|(_, w)| w.keys().any(|k| known(k)))
                .map(|(kind, _)| kind.clone())
                .collect();
        let synced = cx.s.title_buttons.sync;
        if kinds.is_empty() {
            cx.note(tr!("ui-options-title-bars-none"));
        } else if synced {
            cx.note(tr!("ui-options-title-bars-synced"));
        }
        let label_of = |key: &str| -> String {
            buttons
                .iter()
                .find(|(k, _)| k == key)
                .map_or_else(|| key.to_owned(), |(_, l)| l.clone())
        };
        // (not drawn yet this run: its name when last seen)
        let name_of = |kind: &str| match seen.get(kind).or_else(|| cx.s.title_buttons.names.get(kind)) {
            Some(s) if s.many => tr!("ui-options-title-bars-windows-like", title = s.title.clone()).to_string(),
            Some(s) => s.title.clone(),
            None => kind.to_owned(),
        };
        let names: Vec<String> = kinds.iter().map(|k| name_of(k)).collect();
        for (kind, name) in kinds.into_iter().zip(names.iter()) {
            // two kinds of one title (the poser's full and compact
            // windows): told apart by their kind, each row its own
            let name = if names.iter().filter(|n| *n == name).count() > 1 {
                format!("{name} ({kind})")
            } else {
                name.clone()
            };
            let choices = cx.s.title_buttons.windows.get(&kind).cloned().unwrap_or_default();
            let list = |shown: bool| {
                choices
                    .iter()
                    .filter(|(k, v)| **v == shown && known(k))
                    .map(|(k, _)| label_of(k))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let mut summary = Vec::new();
            let hidden = list(false);
            if !hidden.is_empty() {
                summary.push(tr!("ui-options-title-bars-hidden", buttons = hidden).to_string());
            }
            let shown = list(true);
            if !shown.is_empty() {
                summary.push(tr!("ui-options-title-bars-shown", buttons = shown).to_string());
            }
            let summary = summary.join(" · ");
            let (k1, k2) = (kind.clone(), kind.clone());
            let track = Custom {
                path: "title_buttons",
                modified: move |s: &Settings, d: &Settings| s.title_buttons.windows.get(&k1) != d.title_buttons.windows.get(&k1),
                reset: move |s: &mut Settings, _: &Settings| s.title_buttons.apply(Edit::ForgetWindow { kind: k2.clone() }),
            };
            // (its reset forgets them; synced: kept, waiting, dimmed)
            cx.link_as(format_args!("title_buttons.window.{}", LinkPart(&kind))).row(
                &name,
                tr!("ui-options-title-bars-window-hint"),
                &track,
                |ui, _| {
                    ui.add_enabled_ui(!synced, |ui| {
                        ui.label(egui::RichText::new(&summary).size(12.0).color(p.muted));
                    });
                    false
                },
            );
        }
        cx.link_as("title_buttons.reset").row(
            tr!("ui-options-title-bars-reset"),
            tr!("ui-options-title-bars-reset-hint"),
            // (the rows above count the choices as modified, and reset them)
            &Nothing,
            |ui, s| {
                use crate::ui::widgets::{ActionKind, action_button};
                let all_shown = s.title_buttons.all_shown();
                let button = ui.add_enabled_ui(!all_shown, |ui| {
                    action_button(
                        ui,
                        &p,
                        "eye-filled",
                        tr!("ui-options-title-bars-reset-button"),
                        ActionKind::Flat,
                        egui::Vec2::new(0.0, 26.0),
                    )
                });
                let clicked = button.inner.clicked();
                if clicked {
                    s.title_buttons.apply(Edit::ForgetAll);
                }
                clicked
            },
        );
    });
}
