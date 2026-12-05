//! The Setup tab: Get started the first time, the plug-in in each Blender
//! found (`installer.rs`), the Maya plug-in, the manual ZIP and the
//! connection.

use super::*;

pub(super) fn show(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    let first = !live.installer.scanned && !live.installer.busy && live.snapshot.is_none() && !connected(live);
    if first {
        get_started(live, ui, p);
    }
    blender(live, ui, p, first);
    maya(live, ui, p);
    manual_zip(live, ui, p);
    connection(live, ui, p);
}

/// The three steps, until a first search or a first connection.
fn get_started(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    card(
        ui,
        p,
        Some((
            "plug-connected",
            aurora_i18n::tr!("livemesh-get-started"),
            aurora_i18n::tr!("livemesh-get-started-note"),
        )),
        |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let busy = live.installer.busy;
            if step(
                ui,
                p,
                "1",
                aurora_i18n::tr!("livemesh-step-install"),
                aurora_i18n::tr!("livemesh-step-install-text"),
                Some(("search-filled", aurora_i18n::tr!("blender-live-detect"), !busy)),
            ) {
                live.installer_scan = true;
            }
            step(
                ui,
                p,
                "2",
                aurora_i18n::tr!("livemesh-step-connect"),
                aurora_i18n::tr!("livemesh-step-connect-text"),
                None,
            );
            step(
                ui,
                p,
                "3",
                aurora_i18n::tr!("livemesh-step-see"),
                aurora_i18n::tr!("livemesh-step-see-text"),
                None,
            );
        },
    );
}

/// A numbered step: its number on the accent tile, what to do, and its
/// button. True when the button is clicked.
fn step(ui: &mut egui::Ui, p: &Palette, number: &str, title: &str, detail: &str, button: Option<(&str, &str, bool)>) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(p.raised.gamma_multiply(0.45))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (tile, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                ui.painter()
                    .rect_filled(tile, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.16));
                ui.painter().text(
                    tile.center(),
                    egui::Align2::CENTER_CENTER,
                    number,
                    egui::FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx())),
                    p.violet_light,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some((icon, label, enabled)) = button {
                        clicked = action(ui, p, icon, label, widgets::ActionKind::Flat, enabled).clicked();
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(title)
                                    .size(12.5)
                                    .family(crate::ui::fonts::semibold(ui.ctx()))
                                    .color(p.ink),
                            )
                            .wrap(),
                        );
                        ui.add(egui::Label::new(RichText::new(detail).size(11.0).color(p.muted)).wrap());
                    });
                });
            });
        });
    clicked
}

/// The Blender card: what the installer did, each Blender found with its
/// plug-in and its action, then the search and Install in Blender.
fn blender(live: &mut Live, ui: &mut egui::Ui, p: &Palette, first: bool) {
    use super::super::installer::{Action, Phase};
    let version = aurora_i18n::tr!("livemesh-blender-included", version = super::super::addon::version());
    card(
        ui,
        p,
        Some(("brand-blender", aurora_i18n::tr!("livemesh-blender"), &version)),
        |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let installer = &live.installer;
            if installer.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(match installer.phase() {
                        Phase::Choosing => aurora_i18n::tr!("blender-live-choosing"),
                        Phase::Scanning => aurora_i18n::tr!("blender-live-detecting"),
                        Phase::Checking => aurora_i18n::tr!("blender-live-checking"),
                        Phase::Installing => aurora_i18n::tr!("blender-live-installing"),
                    });
                });
            } else if installer.scanned && installer.installations.is_empty() {
                note(ui, p, aurora_i18n::tr!("blender-live-no-installations"));
            } else if !installer.scanned && installer.installations.is_empty() {
                note(ui, p, aurora_i18n::tr!("livemesh-not-searched"));
            }
            if let Some(report) = &installer.success {
                let [major, minor, patch] = report.version;
                ui.colored_label(
                    p.success,
                    aurora_i18n::tr!("blender-live-install-success", version = format!("{major}.{minor}.{patch}")),
                );
                if let Some(backup) = &report.backup {
                    note(ui, p, &aurora_i18n::tr!("blender-live-backup", path = backup.display().to_string()));
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(aurora_i18n::tr!(
                            "blender-live-install-location",
                            path = report.target.display().to_string()
                        ))
                        .size(11.5)
                        .color(p.muted),
                    )
                    .wrap(),
                )
                .on_hover_text(report.profile.display().to_string());
            }
            if let Some(error) = &installer.error {
                ui.colored_label(p.danger, aurora_i18n::tr!("blender-live-installer-error", error = error.as_str()));
            }
            let mut target = None;
            for installation in &installer.installations {
                ui.push_id(&installation.executable, |ui| {
                    egui::Frame::new()
                        .fill(p.raised.gamma_multiply(0.45))
                        .corner_radius(ui.visuals().window_corner_radius)
                        .inner_margin(egui::Margin {
                            left: 10,
                            right: 8,
                            top: 7,
                            bottom: 7,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let state = installation.action();
                            let report = &installation.report;
                            ui.horizontal(|ui| {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let (icon, label) = match state {
                                        Action::Install => ("download-filled", aurora_i18n::tr!("blender-live-install")),
                                        Action::Update => ("download-filled", aurora_i18n::tr!("blender-live-update")),
                                        Action::Enable => ("plug-connected", aurora_i18n::tr!("blender-live-enable-addon")),
                                        Action::Reinstall => ("refresh", aurora_i18n::tr!("blender-live-reinstall")),
                                        Action::Newer => ("", aurora_i18n::tr!("blender-live-newer")),
                                        Action::Unsupported => ("", aurora_i18n::tr!("blender-live-unsupported-version")),
                                        Action::Failed => ("", aurora_i18n::tr!("blender-live-detection-failed")),
                                    };
                                    let tip = report.error.as_deref().unwrap_or(label);
                                    match state {
                                        Action::Install | Action::Update | Action::Enable => {
                                            if action(ui, p, icon, label, widgets::ActionKind::Flat, !installer.busy)
                                                .on_hover_text(tip)
                                                .clicked()
                                            {
                                                target = Some(installation.executable.clone());
                                            }
                                        }
                                        Action::Reinstall => {
                                            // up to date: said in green, Reinstall
                                            // kept within reach
                                            if widgets::icon_button(ui, p, icon, label, !installer.busy) {
                                                target = Some(installation.executable.clone());
                                            }
                                            ui.label(RichText::new(aurora_i18n::tr!("livemesh-up-to-date")).size(11.5).color(p.success));
                                        }
                                        _ => {
                                            ui.label(RichText::new(label).size(11.5).color(p.muted)).on_hover_text(tip);
                                        }
                                    }
                                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(installation.label())
                                                    .size(12.5)
                                                    .family(crate::ui::fonts::semibold(ui.ctx()))
                                                    .color(p.ink),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(installation.path_label());
                                        let status = if let Some(version) = &report.plugin_version {
                                            aurora_i18n::tr!("blender-live-installed-version", version = version.as_str())
                                        } else {
                                            aurora_i18n::tr!("blender-live-not-installed").to_owned()
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("{status} · {}", installation.path_label()))
                                                    .size(11.0)
                                                    .color(p.muted),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(installation.path_label());
                                    });
                                });
                            });
                        });
                });
            }
            if target.is_some() {
                live.installer_target = target;
            }
            let busy = live.installer.busy;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // the first time, Get started holds the search
                if !first
                    && action(
                        ui,
                        p,
                        "search-filled",
                        aurora_i18n::tr!("blender-live-detect"),
                        widgets::ActionKind::Flat,
                        !busy,
                    )
                    .clicked()
                {
                    live.installer_scan = true;
                }
                if action(
                    ui,
                    p,
                    "folder-filled",
                    aurora_i18n::tr!("livemesh-install-in-blender"),
                    widgets::ActionKind::Flat,
                    !busy,
                )
                .on_hover_text(aurora_i18n::tr!("blender-live-choose-executable"))
                .clicked()
                {
                    live.installer_choose = true;
                }
            });
            note(ui, p, aurora_i18n::tr!("blender-live-plugins-help"));
        },
    );
}

/// The Maya plug-in: its version, how to install it and the save action.
/// No detection or installer runs from here: Maya installs it itself from
/// the dropped install.mel.
fn maya(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    let version = aurora_i18n::tr!("livemesh-maya-included", version = super::super::addon::maya_version());
    card(ui, p, Some(("package", aurora_i18n::tr!("livemesh-maya"), &version)), |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        if action_row(
            ui,
            p,
            "download-filled",
            aurora_i18n::tr!("livemesh-maya-plugin"),
            aurora_i18n::tr!("blender-live-maya-instructions"),
            Some((
                "download-filled",
                aurora_i18n::tr!("livemesh-save-plugin"),
                widgets::ActionKind::Flat,
                !live.maya_addon.busy,
            )),
            None,
        ) {
            live.save_maya_addon = true;
        }
        if live.maya_addon.saved {
            ui.colored_label(p.success, aurora_i18n::tr!("blender-live-maya-saved"));
        }
        if let Some(error) = &live.maya_addon.error {
            ui.colored_label(p.danger, aurora_i18n::tr!("blender-live-addon-error", error = error.as_str()));
        }
    });
}

/// The Blender plug-in as a ZIP to install by hand, folded.
fn manual_zip(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    card(ui, p, None, |ui| {
        widgets::collapsing(
            ui,
            p,
            "blender_live_manual_zip",
            aurora_i18n::tr!("blender-live-manual-install"),
            false,
            |ui| {
                note(ui, p, aurora_i18n::tr!("blender-live-instructions"));
                ui.add_enabled_ui(!live.addon.busy, |ui| {
                    widgets::radio_value(
                        ui,
                        p,
                        &mut live.addon.legacy,
                        false,
                        aurora_i18n::tr!("blender-live-package-extension"),
                    );
                    widgets::radio_value(ui, p, &mut live.addon.legacy, true, aurora_i18n::tr!("blender-live-package-legacy"));
                });
                if action(
                    ui,
                    p,
                    "download-filled",
                    aurora_i18n::tr!("livemesh-save-blender-plugin"),
                    widgets::ActionKind::Flat,
                    !live.addon.busy,
                )
                .clicked()
                {
                    live.save_addon = true;
                }
                if live.addon.saved {
                    ui.colored_label(p.violet_light, aurora_i18n::tr!("blender-live-addon-saved"));
                }
                if let Some(error) = &live.addon.error {
                    ui.colored_label(p.danger, aurora_i18n::tr!("blender-live-addon-error", error = error.as_str()));
                }
            },
        );
    });
}

/// The connection, folded: the port, and Remove all meshes.
fn connection(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    let sources = live.snapshot.as_ref().map(|s| s.sources.clone()).unwrap_or_default();
    card(ui, p, None, |ui| {
        widgets::collapsing(
            ui,
            p,
            "blender_live_connection",
            aurora_i18n::tr!("blender-live-connection"),
            false,
            |ui| {
                widgets::form_row(ui, p, aurora_i18n::tr!("blender-live-port"), |ui| {
                    ui.add_enabled(!live.running(), egui::DragValue::new(&mut live.port).range(1024..=65535));
                    ui.label(RichText::new(aurora_i18n::tr!("livemesh-port-local")).size(11.5).color(p.muted));
                });
                note(ui, p, aurora_i18n::tr!("livemesh-port-note"));
                if action(
                    ui,
                    p,
                    "trash-filled",
                    aurora_i18n::tr!("blender-live-clear"),
                    widgets::ActionKind::FlatDanger,
                    sources.iter().any(|s| live.state(s.id) != SourceState::Removed),
                )
                .clicked()
                {
                    for source in &sources {
                        live.set_state(source.id, SourceState::Removed);
                    }
                }
            },
        );
    });
}
