// Original copyright notices of the code this file ports or follows, from the
// Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/skins/default/xui/en/panel_preferences_setup.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by Liny Odell (FS:LO, browser home page)
//   [Firestorm] newview/app_settings/settings.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by PanteraPolnocy (no neighbour region connections)
//   [Firestorm] newview/llfloaterpreference.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/llfloaterpreference.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Network and cache: the bandwidth, the download
//! connections and the neighbouring regions, the disk cache (its size, its
//! folder: the Legacy Viewer's Network & Files › CacheLocation, applied at
//! the next start), the web browser, the proxies (`proxy.rs`), the logs and
//! the Dev Toolbox.

use super::super::cx::{Cx, Nothing, field, fields};
use super::super::{Folder, FolderChoice, SLIDER_W, format_bytes, path_label};
use crate::settings::{BrowserBehavior, DownloadConnections};
use crate::ui::widgets::{self, ActionKind, action_button};
use egui::{RichText, Vec2};

pub fn page(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("grids-list"), |cx| {
        cx.link_as("network.grids")
            .row(tr!("grids-manage"), tr!("grids-description"), &Nothing, |ui, _| {
                if ui.button(tr!("grids-manage")).clicked() {
                    crate::ui::grids::request_open(ui.ctx());
                }
                false
            });
    });
    cx.group(tr!("ui-options-network"), |cx| {
        // (the step of the Legacy Viewer's slider, panel_preferences_setup.xml,
        // which stops at 3,000; ours goes up to what asks the most)
        cx.row(
            tr!("ui-options-maximum-bandwidth"),
            tr!("ui-options-maximum-bandwidth-hint"),
            &field!(bandwidth_kbps),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.bandwidth_kbps, 50..=aurora_net::throttle::MAX_SETTING_KBPS as u32)
                        .custom_parser(aurora_i18n::parse_number)
                        .step_by(50.0)
                        .suffix(tr!("bandwidth-kbps-suffix"))
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        // Aurora's own: the adaptive pace by default, the Legacy Viewer's
        // bounded connections or a number of the user's own when asked, and
        // never more than the bounded ones for an adapter known to drop under
        // the adaptive pace (net_adapters.rs, #1545)
        let detected = crate::net_adapters::detected();
        let mut hint = tr!("ui-options-download-connections-help").to_owned();
        if let Some(adapter) = detected {
            hint.push('\n');
            hint.push_str(&tr!("ui-options-download-connections-detected", adapter = adapter.to_owned()));
        }
        let choices = download_choices(detected);
        let choices: Vec<_> = choices.iter().map(|(v, l, why)| (*v, *l, why.as_deref())).collect();
        cx.unfolded().combo_blocked(
            tr!("ui-options-download-connections"),
            &hint,
            &field!(download_connections),
            &choices,
        );
        let custom = cx.s.download_connections == DownloadConnections::Custom;
        cx.conditional(custom, |cx| cx.subs(!custom, |cx| downloads_at_once(cx, detected)));
        // Legacy Viewer › Move & View (FSDisableNeighbourRegionConnections)
        cx.toggle(
            tr!("ui-options-no-neighbour-regions"),
            tr!("ui-options-no-neighbour-regions-help"),
            &field!(no_neighbour_regions),
        );
    });
    cx.group(tr!("ui-options-disk-cache"), |cx| {
        // The search skips group titles, and neither the size nor the usage
        // row says "cache" itself: they carry the title as a keyword, so a
        // search for the cache lists them with Clear cache (#6533).
        cx.keywords(tr!("ui-options-disk-cache")).row(
            tr!("ui-options-maximum-size"),
            tr!("ui-options-textures-meshes-animations-shared-across-regions-objects-per-region"),
            &field!(cache_size_mb),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.cache_size_mb, 512..=65536)
                        .custom_parser(aurora_i18n::parse_number)
                        .logarithmic(true)
                        .suffix(tr!("memory-mb-suffix"))
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        cx.link_as("network.cache_usage").keywords(tr!("ui-options-disk-cache")).row_with(
            tr!("ui-options-usage"),
            tr!("ui-options-least-recently-used-files-are-removed-when-the-limit"),
            &Nothing,
            |ui, s, st, _| {
                let used = st.cache_usage;
                let limit = s.cache_size_mb as u64 * 1024 * 1024;
                let frac = (used as f32 / limit.max(1) as f32).clamp(0.0, 1.0);
                let text = format!("{} / {}", format_bytes(used), format_bytes(limit));
                widgets::progress(ui, &p, "cache_usage", frac, SLIDER_W + 60.0, &text, None);
                false
            },
        );
        cx.below().row_with(
            tr!("ui-options-cache-folder"),
            tr!("ui-options-cache-folder-help"),
            &fields!(cache_location),
            |ui, s, st, r| {
                let mut changed = false;
                ui.vertical(|ui| {
                    // The folder chosen is shown at once, marked as waiting
                    // for the restart with the one still in use, so that the
                    // row never reads as gone back. Firestorm and Alchemy
                    // keep the folder in use in their field and say the move
                    // in an alert (LLFloaterPreference::changeCachePath).
                    let in_use = crate::settings::cache_dir();
                    match crate::cache_location::pending(&s.cache_location) {
                        Some(next) => {
                            path_label(ui, &p, &next, ui.available_width());
                            ui.label(
                                RichText::new(tr!(
                                    "ui-options-cache-folder-pending",
                                    path = crate::cache_location::display(&in_use)
                                ))
                                .size(11.5)
                                .color(p.warn),
                            );
                        }
                        None => path_label(ui, &p, &in_use, ui.available_width()),
                    }
                    ui.horizontal(|ui| {
                        let size = Vec2::new(0.0, 24.0);
                        if action_button(ui, &p, "folder-filled", tr!("ui-options-change-folder"), ActionKind::Flat, size).clicked() {
                            r.folder = Some((Folder::Cache, FolderChoice::Pick));
                        }
                        if !s.cache_location.is_empty()
                            && action_button(ui, &p, "restore", tr!("ui-options-default-folder"), ActionKind::Flat, size).clicked()
                        {
                            s.cache_location.clear();
                            crate::cache_location::picked("", true);
                            // onClickResetCache: the alert, unless the
                            // default folder is the one in use
                            st.cache_move_notice = crate::cache_location::pending("");
                            changed = true;
                        }
                    });
                });
                changed
            },
        );
        cx.link_as("network.clear_cache").row_with(
            tr!("ui-options-clear-cache"),
            tr!("ui-options-everything-will-be-downloaded-again-as-needed"),
            &Nothing,
            |ui, _, st, r| {
                let label = if st.cache_clearing {
                    tr!("ui-options-deleting")
                } else {
                    tr!("ui-options-clear-cache")
                };
                if ui
                    .add_enabled_ui(!st.cache_clearing, |ui| {
                        action_button(ui, &p, "trash-filled", label, ActionKind::FlatDanger, Vec2::new(0.0, 26.0)).clicked()
                    })
                    .inner
                {
                    r.clear_cache = true;
                }
                false
            },
        );
    });
    cx.group(tr!("ui-options-web-browser"), |cx| {
        cx.row(
            tr!("ui-options-browser-behavior"),
            tr!("ui-options-browser-behavior-help"),
            &field!(browser_behavior),
            |ui, s| {
                let mut changed = false;
                let selected = s.browser_behavior;
                ui.vertical(|ui| {
                    for (behavior, label) in [
                        (BrowserBehavior::SystemForAll, tr!("ui-options-browser-system-all")),
                        (BrowserBehavior::BuiltInForSecondLife, tr!("ui-options-browser-second-life")),
                        (BrowserBehavior::BuiltInForAll, tr!("ui-options-browser-internal-all")),
                    ] {
                        if widgets::radio(ui, &p, selected == behavior, label).clicked() {
                            changed |= s.browser_behavior != behavior;
                            s.browser_behavior = behavior;
                        }
                    }
                });
                changed
            },
        );
        // Network & Files › Browser home page (panel_preferences_setup.xml,
        // FSBrowserHomePage)
        cx.row(
            tr!("ui-options-browser-home-page"),
            tr!("ui-options-browser-home-page-help"),
            &field!(browser_home_page),
            |ui, s| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.browser_home_page)
                        .desired_width(SLIDER_W + 60.0)
                        .char_limit(4096)
                        .hint_text(crate::ui::web_browser::DEFAULT_HOME),
                )
                .changed()
            },
        );
        // Network & Files › Enable Javascript (panel_preferences_setup.xml,
        // BrowserJavascriptEnabled); the help says what the Legacy Viewer's
        // DisableJavascriptBreaksSearch warns of
        cx.toggle(
            tr!("ui-options-browser-javascript"),
            tr!("ui-options-browser-javascript-help"),
            &field!(media.javascript),
        );
    });
    super::proxy::group(cx);
    cx.group(tr!("ui-options-logs-and-tools"), |cx| {
        cx.link_as("network.session_log").row(
            tr!("ui-options-session-log"),
            tr!("ui-options-aurora-log-previous-session-aurora-previous-log"),
            &Nothing,
            |ui, _| {
                if action_button(
                    ui,
                    &p,
                    "folder-open-filled",
                    tr!("ui-options-open-folder"),
                    ActionKind::Flat,
                    Vec2::new(0.0, 26.0),
                )
                .clicked()
                {
                    crate::logging::open_logs_dir();
                }
                false
            },
        );
        // the former Debug page of the window
        cx.link_as("network.debug_tools").row_with(
            tr!("ui-options-debug-tools"),
            tr!("ui-options-debug-tools-help"),
            &Nothing,
            |ui, _, _, r| {
                if action_button(
                    ui,
                    &p,
                    "code-circle-filled",
                    tr!("ui-options-open-dev-toolbox"),
                    ActionKind::Flat,
                    Vec2::new(0.0, 26.0),
                )
                .clicked()
                {
                    r.open_dev_toolbox = true;
                }
                false
            },
        );
    });
}

/// The number of the Custom choice. With an adapter known to drop, the slider
/// stops at what it carries and the help says why; a higher number saved
/// before is shown as that, and stays saved until the slider is moved.
fn downloads_at_once(cx: &mut Cx, detected: Option<&str>) {
    use aurora_i18n::tr;
    let range = crate::net_adapters::custom_range(detected);
    let mut hint = tr!("ui-options-downloads-at-once-help").to_owned();
    if let Some(adapter) = detected {
        let most = *range.end();
        hint.push('\n');
        hint.push_str(&tr!(
            "ui-options-downloads-at-once-most",
            count = most,
            adapter = adapter.to_owned()
        ));
    }
    cx.row(tr!("ui-options-downloads-at-once"), &hint, &field!(downloads_at_once), |ui, s| {
        let mut shown = s.downloads_at_once.clamp(*range.start(), *range.end());
        let changed = super::super::slider(ui, &mut shown, range, "");
        if changed {
            s.downloads_at_once = shown;
        }
        changed
    });
}

/// The download connections' choices, and why one cannot be picked: with
/// an adapter known to drop under the adaptive pace, "Follow the
/// connection" would take it offline until a reboot (#1545).
fn download_choices(detected: Option<&str>) -> [(DownloadConnections, &'static str, Option<String>); 4] {
    use aurora_i18n::tr;
    let blocked = detected.map(|adapter| tr!("ui-options-download-connections-blocked", adapter = adapter.to_owned()).to_string());
    [
        (
            DownloadConnections::Automatic,
            tr!("ui-options-download-connections-automatic"),
            None,
        ),
        (
            DownloadConnections::Adaptive,
            tr!("ui-options-download-connections-adaptive"),
            blocked,
        ),
        (DownloadConnections::Limited, tr!("ui-options-download-connections-limited"), None),
        (DownloadConnections::Custom, tr!("ui-options-download-connections-custom"), None),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_the_connection_is_blocked_only_with_an_adapter_known_to_drop() {
        let free = download_choices(None);
        assert!(free.iter().all(|(_, _, why)| why.is_none()), "nothing blocked without the adapter");
        let aqtion = download_choices(Some("Marvell AQtion 10Gbit Network Adapter"));
        for (choice, _, why) in &aqtion {
            assert_eq!(
                why.is_some(),
                *choice == DownloadConnections::Adaptive,
                "only follow the connection is blocked: {choice:?}"
            );
        }
        let why = aqtion[1].2.as_deref().unwrap_or_default();
        assert!(
            why.contains("Marvell AQtion 10Gbit Network Adapter"),
            "the reason names the adapter: {why}"
        );
    }
}
