// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Floating Soft-Tissue Physics Tuner window.

use super::widgets::{self, ActionKind, ChoiceList as _, TextPolicy};
use crate::{
    scene::soft_tissue::{RingPreviewTarget, SoftTissuePreset, SoftTissueScope, SoftTissueSettings, SoftTissueTier, ZoneTuning},
    theme::Palette,
};
use aurora_i18n::tr;
use egui::{Rect, RichText, Sense, Shape, Vec2, pos2, vec2};

pub const WINDOW: &str = "soft_tissue_tuner";

const GUTTER: f32 = 18.0;
const EDGE: f32 = 8.0;
const SUB_INDENT: f32 = 16.0;
const ROW_MIN_H: f32 = 30.0;
const SLIDER_W: f32 = 124.0;
const NUMBER_W: f32 = 66.0;
const SWITCH_CTRL_W: f32 = 44.0;

/// Keeps active slider drags locked over card hover.
#[derive(Clone, Copy, Default)]
struct RingPreviewPick {
    hover: Option<RingPreviewTarget>,
    active: Option<RingPreviewTarget>,
}

impl RingPreviewPick {
    fn resolve(&self) -> Option<RingPreviewTarget> {
        self.active.or(self.hover)
    }
}

pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    open: &mut bool,
    s: &mut SoftTissueSettings,
    master_physics_on: bool,
) -> (bool, Option<RingPreviewTarget>) {
    if !*open {
        return (false, None);
    }

    let defaults = SoftTissueSettings::default();
    let mut still_open = *open;
    let mut changed = false;
    let mut preview = RingPreviewPick::default();

    let mut floater = widgets::Floater::new(WINDOW, tr!("soft-tissue-title"), egui::pos2(420.0, 64.0), Vec2::new(476.0, 604.0))
        .help(tr!("soft-tissue-help"));
    floater.min_size = Vec2::new(380.0, 420.0);

    floater.show(ctx, p, &mut still_open, |ui| {
        let mode_id = ui.make_persistent_id("soft_tissue_ui_advanced");
        let tab_id = ui.make_persistent_id("soft_tissue_ui_tab");
        let pin_id = ui.make_persistent_id("soft_tissue_pin_rings");
        let last_ring_id = ui.make_persistent_id("soft_tissue_last_ring");
        let mut advanced = ctx.data(|d| d.get_temp::<bool>(mode_id).unwrap_or(false));
        let mut active_tab = ctx.data(|d| d.get_temp::<usize>(tab_id).unwrap_or(0)).min(4);
        let mut pin_rings = ctx.data(|d| d.get_temp::<bool>(pin_id).unwrap_or(false));
        let mut last_ring = ctx.data(|d| d.get_temp::<Option<RingPreviewTarget>>(last_ring_id).flatten());

        widgets::surface(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            if !master_physics_on {
                ui.label(RichText::new(tr!("soft-tissue-master-off")).size(12.0).color(p.warn));
                ui.add_space(4.0);
            }

            ui.horizontal(|ui| {
                let scope_lbl = ui
                    .add(egui::Label::new(RichText::new(tr!("ui-options-soft-tissue-scope")).strong().color(p.ink)).sense(Sense::hover()));
                with_tip(scope_lbl, tr!("soft-tissue-tip-scope"));

                let prev = s.scope;
                let combo = egui::ComboBox::from_id_salt("soft_tissue_scope_combo")
                    .selected_text(scope_label(s.scope))
                    .width(142.0)
                    .truncate()
                    .show_choices(ui, |ui| {
                        for choice in [
                            SoftTissueScope::Off,
                            SoftTissueScope::SelfOnly,
                            SoftTissueScope::FriendsOnly,
                            SoftTissueScope::AllAvatars,
                        ] {
                            widgets::choice_value(ui, &mut s.scope, choice, scope_label(choice));
                        }
                    });
                with_tip(combo.response, tr!("soft-tissue-tip-scope"));
                if s.scope != prev {
                    changed = true;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut mode_idx = usize::from(advanced);
                    if widgets::segmented(
                        ui,
                        p,
                        &mut mode_idx,
                        &[(tr!("soft-tissue-mode-simple"), true), (tr!("soft-tissue-mode-advanced"), true)],
                    ) {
                        advanced = mode_idx == 1;
                    }
                });
            });

            ui.add_space(4.0);

            ui.add_enabled_ui(s.active(), |ui| {
                ui.horizontal(|ui| {
                    let preset_lbl = ui.add(egui::Label::new(RichText::new(tr!("soft-tissue-preset")).color(p.ink)).sense(Sense::hover()));
                    with_tip(preset_lbl, tr!("soft-tissue-tip-preset"));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let reset_btn =
                            widgets::action_button(ui, p, "restore", tr!("soft-tissue-reset"), ActionKind::Flat, Vec2::new(0.0, 24.0));
                        if with_tip(reset_btn, tr!("soft-tissue-tip-reset")).clicked() {
                            let keep_scope = s.scope;
                            let keep_tier = s.tier;
                            let keep_profiles = s.profiles.clone();
                            let prev_fit = s.clone();
                            *s = SoftTissueSettings::default();
                            s.scope = keep_scope;
                            s.tier = keep_tier;
                            s.profiles = keep_profiles;
                            s.copy_fit_from(&prev_fit);
                            s.tail = prev_fit.tail;
                            changed = true;
                        }

                        let prev = s.preset;
                        let preset_combo = egui::ComboBox::from_id_salt("soft_tissue_preset_combo")
                            .selected_text(preset_label(s.preset))
                            .width(158.0)
                            .truncate()
                            .show_choices(ui, |ui| {
                                for choice in [
                                    SoftTissuePreset::SlFaithfulPlus,
                                    SoftTissuePreset::Natural,
                                    SoftTissuePreset::Athletic,
                                    SoftTissuePreset::Soft,
                                    SoftTissuePreset::Structured,
                                ] {
                                    widgets::choice_value(ui, &mut s.preset, choice, preset_label(choice));
                                }
                            });
                        with_tip(preset_combo.response, tr!("soft-tissue-tip-preset"));
                        if s.preset != prev {
                            s.apply_preset(s.preset);
                            changed = true;
                        }
                    });
                });

                ui.add_space(4.0);
                let prof_name_id = ui.make_persistent_id("soft_tissue_profile_name");
                let mut prof_name = ctx.data(|d| d.get_temp::<String>(prof_name_id).unwrap_or_default());
                ui.horizontal(|ui| {
                    let lbl = ui.add(egui::Label::new(RichText::new(tr!("soft-tissue-profile")).color(p.ink)).sense(Sense::hover()));
                    with_tip(lbl, tr!("soft-tissue-tip-profile"));

                    let mut load_target: Option<String> = None;
                    let selected_text = if prof_name.trim().is_empty() {
                        tr!("soft-tissue-profile-none")
                    } else {
                        prof_name.as_str()
                    };
                    let combo = egui::ComboBox::from_id_salt("soft_tissue_profile_combo")
                        .selected_text(selected_text)
                        .width(116.0)
                        .truncate()
                        .show_choices(ui, |ui| {
                            if s.profiles.is_empty() {
                                ui.label(RichText::new(tr!("soft-tissue-profile-empty")).size(11.5).color(p.muted));
                            } else {
                                for prof in s.profiles.iter() {
                                    let sel = prof.name.eq_ignore_ascii_case(prof_name.trim());
                                    if ui.selectable_label(sel, &prof.name).clicked() {
                                        load_target = Some(prof.name.clone());
                                    }
                                }
                            }
                        });
                    with_tip(combo.response, tr!("soft-tissue-tip-profile"));
                    if let Some(name) = load_target {
                        if s.load_profile(&name) {
                            prof_name = name;
                            changed = true;
                        }
                    }

                    ui.add(
                        egui::TextEdit::singleline(&mut prof_name)
                            .desired_width(92.0)
                            .hint_text(tr!("soft-tissue-profile-hint")),
                    );

                    let can_save = !prof_name.trim().is_empty()
                        && (s.profiles.len() < 12 || s.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(prof_name.trim())));
                    ui.add_enabled_ui(can_save, |ui| {
                        if with_tip(widgets::flat_button(ui, p, tr!("soft-tissue-profile-save")), tr!("soft-tissue-tip-profile-save")).clicked()
                            && s.save_profile(&prof_name)
                        {
                            changed = true;
                        }
                    });
                    let can_del = s.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(prof_name.trim()));
                    ui.add_enabled_ui(can_del, |ui| {
                        if with_tip(widgets::flat_button(ui, p, tr!("soft-tissue-profile-delete")), tr!("soft-tissue-tip-profile-delete")).clicked()
                            && s.delete_profile(&prof_name)
                        {
                            prof_name.clear();
                            changed = true;
                        }
                    });
                });
                ctx.data_mut(|d| d.insert_temp(prof_name_id, prof_name));
            });
        });

        ui.add_space(6.0);

        if advanced {
            widgets::tabs(
                ui,
                p,
                &mut active_tab,
                &[
                    (tr!("soft-tissue-tab-general"), true),
                    (tr!("soft-tissue-tab-contact"), true),
                    (tr!("soft-tissue-tab-body"), true),
                    (tr!("soft-tissue-tab-face"), true),
                    (tr!("soft-tissue-tab-fit"), true),
                ],
            );
            ui.add_space(4.0);
        }

        let mut edited_tuning = false;
        let available = ui.available_height().max(0.0);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("soft_tissue_body", advanced, active_tab))
            .max_height(available)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !advanced {
                    ui.add_enabled_ui(s.active(), |ui| {
                        let (c, e) = show_simple(ui, p, s, &defaults, &mut preview);
                        changed |= c;
                        edited_tuning |= e;
                    });
                    changed |= show_tail_card(ui, p, s, &defaults, &mut preview, false);
                    ui.add_space(6.0);
                    changed |= show_bento_ears_card(ui, p, s, &defaults, false);
                } else {
                    ui.add_enabled_ui(s.active(), |ui| {
                        let (c, e) = match active_tab {
                            0 => show_tab_general(ui, p, s, &defaults),
                            1 => show_tab_contact(ui, p, s, &defaults),
                            2 => show_tab_body(ui, p, s, &defaults),
                            3 => show_tab_face(ui, p, s, &defaults),
                            _ => (show_tab_fit(ui, p, s, &defaults, &mut preview, &mut pin_rings), false),
                        };
                        changed |= c;
                        edited_tuning |= e;
                    });
                    if active_tab == 1 {
                        changed |= show_tail_card(ui, p, s, &defaults, &mut preview, true);
                        ui.add_space(6.0);
                        changed |= show_bento_ears_card(ui, p, s, &defaults, true);
                    }
                }
            });

        if edited_tuning {
            s.preset = SoftTissuePreset::Custom;
            changed = true;
        }
        let mut resolved_preview = preview.resolve();
        if let Some(cur) = resolved_preview {
            last_ring = Some(cur);
        } else if pin_rings {
            resolved_preview = last_ring;
        }
        preview.active = resolved_preview;
        ctx.data_mut(|d| {
            d.insert_temp(mode_id, advanced);
            d.insert_temp(tab_id, active_tab);
            d.insert_temp(pin_id, pin_rings);
            d.insert_temp(last_ring_id, last_ring);
        });
    });

    if !still_open {
        *open = false;
        widgets::closed_by_user(ctx, WINDOW);
    }
    if changed {
        s.sanitize();
    }
    (changed, preview.active)
}

fn show_simple(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut SoftTissueSettings,
    d: &SoftTissueSettings,
    preview: &mut RingPreviewPick,
) -> (bool, bool) {
    let mut changed = false;
    let mut edited = false;

    section_card(
        ui,
        p,
        tr!("soft-tissue-simple-feel"),
        Some(tr!("soft-tissue-simple-feel-sub")),
        |ui| {
            edited |= slider_row(
                ui,
                p,
                "sim_int",
                tr!("soft-tissue-intensity"),
                tr!("soft-tissue-tip-intensity"),
                &mut s.intensity,
                d.intensity,
                0.0..=3.0,
                0.05,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "sim_stf",
                tr!("soft-tissue-stiffness"),
                tr!("soft-tissue-tip-stiffness"),
                &mut s.stiffness,
                d.stiffness,
                0.2..=3.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "sim_dmp",
                tr!("soft-tissue-damping"),
                tr!("soft-tissue-tip-damping"),
                &mut s.damping,
                d.damping,
                0.2..=3.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "sim_sup",
                tr!("soft-tissue-support-compression"),
                tr!("soft-tissue-tip-support-compression"),
                &mut s.support_compression,
                d.support_compression,
                0.0..=1.0,
                0.02,
                2,
                "",
            );
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-simple-toggles"),
        Some(tr!("soft-tissue-simple-toggles-sub")),
        |ui| {
            changed |= switch_row(
                ui,
                p,
                "sim_face",
                tr!("soft-tissue-face-enabled"),
                tr!("soft-tissue-tip-face-enabled"),
                &mut s.face_enabled,
                d.face_enabled,
                0.0,
            );
            changed |= switch_row(
                ui,
                p,
                "sim_col",
                tr!("soft-tissue-collisions"),
                tr!("soft-tissue-tip-collisions"),
                &mut s.collisions_enabled,
                d.collisions_enabled,
                0.0,
            );
            ui.add_enabled_ui(s.collisions_enabled, |ui| {
                changed |= switch_row(
                    ui,
                    p,
                    "sim_oth",
                    tr!("soft-tissue-other-avatars"),
                    tr!("soft-tissue-tip-other-avatars"),
                    &mut s.other_avatar_collisions,
                    d.other_avatar_collisions,
                    SUB_INDENT,
                );
                changed |= switch_row(
                    ui,
                    p,
                    "sim_wld",
                    tr!("soft-tissue-world-objects"),
                    tr!("soft-tissue-tip-world-objects"),
                    &mut s.world_collisions,
                    d.world_collisions,
                    SUB_INDENT,
                );
            });
            changed |= switch_row(
                ui,
                p,
                "sim_pos",
                tr!("soft-tissue-active-in-poser"),
                tr!("soft-tissue-tip-active-in-poser"),
                &mut s.active_in_poser,
                d.active_in_poser,
                0.0,
            );
            changed |= switch_row(
                ui,
                p,
                "sim_grv",
                tr!("soft-tissue-world-gravity"),
                tr!("soft-tissue-tip-world-gravity"),
                &mut s.world_gravity_alignment,
                d.world_gravity_alignment,
                0.0,
            );
            changed |= switch_row(
                ui,
                p,
                "sim_tap",
                tr!("soft-tissue-mouse-tap"),
                tr!("soft-tissue-tip-mouse-tap"),
                &mut s.mouse_tap_enabled,
                d.mouse_tap_enabled,
                0.0,
            );
            changed |= switch_row(
                ui,
                p,
                "sim_imp",
                tr!("soft-tissue-impacts"),
                tr!("soft-tissue-tip-impacts"),
                &mut s.impacts_enabled,
                d.impacts_enabled,
                0.0,
            );
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-simple-fit"),
        Some(tr!("soft-tissue-simple-fit-sub")),
        |ui| {
            ui.add_enabled_ui(s.collisions_enabled, |ui| {
                changed |= slider_row_preview(
                    ui,
                    p,
                    "sim_clr",
                    tr!("soft-tissue-collision-clearance"),
                    tr!("soft-tissue-tip-collision-clearance"),
                    &mut s.collision_clearance,
                    d.collision_clearance,
                    0.35..=1.60,
                    0.02,
                    2,
                    "",
                    preview,
                    RingPreviewTarget::AllClearance,
                );
                edited |= slider_row(
                    ui,
                    p,
                    "sim_fp",
                    tr!("soft-tissue-free-push"),
                    tr!("soft-tissue-tip-free-push"),
                    &mut s.free_push_ratio,
                    d.free_push_ratio,
                    0.40..=0.98,
                    0.02,
                    2,
                    "",
                );
            });
            ui.add_enabled_ui(s.mouse_tap_enabled, |ui| {
                edited |= slider_row(
                    ui,
                    p,
                    "sim_ts",
                    tr!("soft-tissue-tap-strength"),
                    tr!("soft-tissue-tip-tap-strength"),
                    &mut s.tap_strength,
                    d.tap_strength,
                    0.10..=4.0,
                    0.05,
                    2,
                    "",
                );
            });
        },
    );

    ui.label(RichText::new(tr!("soft-tissue-simple-more")).size(11.5).color(p.muted));
    (changed, edited)
}

fn show_tab_general(ui: &mut egui::Ui, p: &Palette, s: &mut SoftTissueSettings, d: &SoftTissueSettings) -> (bool, bool) {
    let mut changed = false;
    let mut edited = false;

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-solver"),
        Some(tr!("soft-tissue-card-solver-sub")),
        |ui| {
            changed |= tier_row(ui, p, s, d);
            changed |= switch_row(
                ui,
                p,
                "st_poser",
                tr!("soft-tissue-active-in-poser"),
                tr!("soft-tissue-tip-active-in-poser"),
                &mut s.active_in_poser,
                d.active_in_poser,
                0.0,
            );
            changed |= switch_row(
                ui,
                p,
                "st_fb",
                tr!("soft-tissue-fallback-unworn"),
                tr!("soft-tissue-tip-fallback-unworn"),
                &mut s.fallback_unworn,
                d.fallback_unworn,
                0.0,
            );
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-budget"),
        Some(tr!("soft-tissue-card-budget-sub")),
        |ui| {
            ui.horizontal(|ui| {
                let lbl = ui.add(egui::Label::new(RichText::new(tr!("soft-tissue-enhance-others")).color(p.ink)).sense(Sense::hover()));
                with_tip(lbl, tr!("soft-tissue-tip-enhance-others"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let prev_scope = s.scope;
                    let combo = egui::ComboBox::from_id_salt("st_crowd_scope_combo")
                        .selected_text(scope_label(s.scope))
                        .width(148.0)
                        .truncate()
                        .show_choices(ui, |ui| {
                            for choice in [
                                SoftTissueScope::SelfOnly,
                                SoftTissueScope::FriendsOnly,
                                SoftTissueScope::AllAvatars,
                            ] {
                                widgets::choice_value(ui, &mut s.scope, choice, scope_label(choice));
                            }
                        });
                    with_tip(combo.response, tr!("soft-tissue-tip-enhance-others"));
                    if s.scope != prev_scope {
                        changed = true;
                    }
                });
            });
            ui.add_enabled_ui(s.scope.includes_others(), |ui| {
                changed |= switch_row(
                    ui,
                    p,
                    "st_othextra",
                    tr!("soft-tissue-others-extra-zones"),
                    tr!("soft-tissue-tip-others-extra-zones"),
                    &mut s.others_extra_zones,
                    d.others_extra_zones,
                    SUB_INDENT,
                );
                let mut max_av = s.max_avatars as f32;
                if slider_row(
                    ui,
                    p,
                    "st_maxav",
                    tr!("soft-tissue-max-avatars"),
                    tr!("soft-tissue-tip-max-avatars"),
                    &mut max_av,
                    d.max_avatars as f32,
                    1.0..=24.0,
                    1.0,
                    0,
                    "",
                ) {
                    s.max_avatars = max_av.round().clamp(1.0, 24.0) as u32;
                    changed = true;
                }
                if slider_row(
                    ui,
                    p,
                    "st_maxd",
                    tr!("soft-tissue-max-distance"),
                    tr!("soft-tissue-tip-max-distance"),
                    &mut s.max_distance,
                    d.max_distance,
                    SoftTissueSettings::MAX_DISTANCE_RANGE,
                    1.0,
                    0,
                    tr!("soft-tissue-unit-m-suffix"),
                ) {
                    changed = true;
                }
            });
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-spring"),
        Some(tr!("soft-tissue-card-spring-sub")),
        |ui| {
            edited |= slider_row(
                ui,
                p,
                "st_intensity",
                tr!("soft-tissue-intensity"),
                tr!("soft-tissue-tip-intensity"),
                &mut s.intensity,
                d.intensity,
                0.0..=3.0,
                0.05,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_stiff",
                tr!("soft-tissue-stiffness"),
                tr!("soft-tissue-tip-stiffness"),
                &mut s.stiffness,
                d.stiffness,
                0.2..=3.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_damp",
                tr!("soft-tissue-damping"),
                tr!("soft-tissue-tip-damping"),
                &mut s.damping,
                d.damping,
                0.2..=3.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_mass",
                tr!("soft-tissue-mass-scale"),
                tr!("soft-tissue-tip-mass-scale"),
                &mut s.mass_scale,
                d.mass_scale,
                0.25..=3.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_rot",
                tr!("soft-tissue-rotational-inertia"),
                tr!("soft-tissue-tip-rotational-inertia"),
                &mut s.rotational_inertia,
                d.rotational_inertia,
                0.0..=2.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_bilat",
                tr!("soft-tissue-bilateral"),
                tr!("soft-tissue-tip-bilateral"),
                &mut s.bilateral_independence,
                d.bilateral_independence,
                0.0..=1.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_cross",
                tr!("soft-tissue-cross-axis"),
                tr!("soft-tissue-tip-cross-axis"),
                &mut s.cross_axis_coupling,
                d.cross_axis_coupling,
                0.0..=1.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_nonlin",
                tr!("soft-tissue-nonlinear"),
                tr!("soft-tissue-tip-nonlinear"),
                &mut s.nonlinear_stiffening,
                d.nonlinear_stiffening,
                0.0..=4.0,
                0.05,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_snap",
                tr!("soft-tissue-snap-guard"),
                tr!("soft-tissue-tip-snap-guard"),
                &mut s.snap_guard_m,
                d.snap_guard_m,
                0.15..=2.0,
                0.05,
                2,
                tr!("soft-tissue-unit-m-suffix"),
            );
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-shape"),
        Some(tr!("soft-tissue-card-shape-sub")),
        |ui| {
            edited |= slider_row(
                ui,
                p,
                "st_tilt",
                tr!("soft-tissue-pendulum-tilt"),
                tr!("soft-tissue-tip-pendulum-tilt"),
                &mut s.pendulum_tilt,
                d.pendulum_tilt,
                0.0..=2.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_squash",
                tr!("soft-tissue-squash-stretch"),
                tr!("soft-tissue-tip-squash-stretch"),
                &mut s.squash_stretch,
                d.squash_stretch,
                0.0..=1.5,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_poisson",
                tr!("soft-tissue-poisson"),
                tr!("soft-tissue-tip-poisson"),
                &mut s.poisson_ratio,
                d.poisson_ratio,
                0.0..=0.48,
                0.01,
                2,
                "",
            );
            changed |= tier2_banner(ui, p, s);
            ui.add_enabled_ui(s.tier == SoftTissueTier::ModalRom, |ui| {
                edited |= slider_row(
                    ui,
                    p,
                    "st_modal",
                    tr!("soft-tissue-modal-strength"),
                    tr!("soft-tissue-tip-modal-strength"),
                    &mut s.modal_strength,
                    d.modal_strength,
                    0.0..=3.0,
                    0.05,
                    2,
                    "",
                );
            });
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-gravity"),
        Some(tr!("soft-tissue-card-gravity-sub")),
        |ui| {
            changed |= switch_row(
                ui,
                p,
                "st_wgrav",
                tr!("soft-tissue-world-gravity"),
                tr!("soft-tissue-tip-world-gravity"),
                &mut s.world_gravity_alignment,
                d.world_gravity_alignment,
                0.0,
            );
            edited |= slider_row(
                ui,
                p,
                "st_grav",
                tr!("soft-tissue-gravity-scale"),
                tr!("soft-tissue-tip-gravity-scale"),
                &mut s.gravity_scale,
                d.gravity_scale,
                0.0..=2.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_sag",
                tr!("soft-tissue-rest-sag"),
                tr!("soft-tissue-tip-rest-sag"),
                &mut s.rest_sag_compensation,
                d.rest_sag_compensation,
                0.0..=1.0,
                0.02,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_water",
                tr!("soft-tissue-underwater-damping"),
                tr!("soft-tissue-tip-underwater-damping"),
                &mut s.underwater_damping,
                d.underwater_damping,
                0.0..=2.0,
                0.02,
                2,
                "",
            );
        },
    );

    (changed, edited)
}

fn show_bento_ears_card(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut SoftTissueSettings,
    d: &SoftTissueSettings,
    advanced: bool,
) -> bool {
    let mut changed = false;
    section_card(
        ui,
        p,
        tr!("soft-tissue-card-bento-ears"),
        Some(tr!("soft-tissue-card-bento-ears-sub")),
        |ui| {
            changed |= switch_row(
                ui,
                p,
                "st_bear_on",
                tr!("soft-tissue-bento-ears-enabled"),
                tr!("soft-tissue-tip-bento-ears-enabled"),
                &mut s.tail.ears.enabled,
                d.tail.ears.enabled,
                0.0,
            );
            ui.add_enabled_ui(s.tail.ears.enabled, |ui| {
                changed |= switch_row(
                    ui,
                    p,
                    "st_bear_self",
                    tr!("soft-tissue-tail-self"),
                    tr!("soft-tissue-tip-tail-self"),
                    &mut s.tail.ears.self_body_collision,
                    d.tail.ears.self_body_collision,
                    SUB_INDENT,
                );
                changed |= switch_row(
                    ui,
                    p,
                    "st_bear_world",
                    tr!("soft-tissue-tail-world"),
                    tr!("soft-tissue-tip-tail-world"),
                    &mut s.tail.ears.world_collision,
                    d.tail.ears.world_collision,
                    SUB_INDENT,
                );
                if advanced {
                    changed |= switch_row(
                        ui,
                        p,
                        "st_bear_oth",
                        tr!("soft-tissue-tail-others"),
                        tr!("soft-tissue-tip-tail-others"),
                        &mut s.tail.ears.other_avatar_collision,
                        d.tail.ears.other_avatar_collision,
                        SUB_INDENT,
                    );
                    changed |= switch_row(
                        ui,
                        p,
                        "st_bear_all",
                        tr!("soft-tissue-tail-all-avatars"),
                        tr!("soft-tissue-tip-tail-all-avatars"),
                        &mut s.tail.ears.all_avatars,
                        d.tail.ears.all_avatars,
                        SUB_INDENT,
                    );
                    changed |= switch_row(
                        ui,
                        p,
                        "st_bear_poser",
                        tr!("soft-tissue-tail-poser"),
                        tr!("soft-tissue-tip-tail-poser"),
                        &mut s.tail.ears.active_in_poser,
                        d.tail.ears.active_in_poser,
                        SUB_INDENT,
                    );
                }
                changed |= slider_row(
                    ui,
                    p,
                    "st_bear_str",
                    tr!("soft-tissue-bento-ears-strength"),
                    tr!("soft-tissue-tip-bento-ears-strength"),
                    &mut s.tail.ears.strength,
                    d.tail.ears.strength,
                    0.0..=2.0,
                    0.05,
                    2,
                    "",
                );
                changed |= slider_row(
                    ui,
                    p,
                    "st_bear_stf",
                    tr!("soft-tissue-tail-stiffness"),
                    tr!("soft-tissue-tip-tail-stiffness"),
                    &mut s.tail.ears.stiffness,
                    d.tail.ears.stiffness,
                    0.10..=1.0,
                    0.02,
                    2,
                    "",
                );
                if advanced {
                    changed |= slider_row(
                        ui,
                        p,
                        "st_bear_dmp",
                        tr!("soft-tissue-tail-damping"),
                        tr!("soft-tissue-tip-tail-damping"),
                        &mut s.tail.ears.damping,
                        d.tail.ears.damping,
                        0.20..=0.98,
                        0.02,
                        2,
                        "",
                    );
                }
            });
        },
    );
    changed
}

fn show_tail_card(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut SoftTissueSettings,
    d: &SoftTissueSettings,
    preview: &mut RingPreviewPick,
    advanced: bool,
) -> bool {
    let mut changed = false;
    section_card(
        ui,
        p,
        tr!("soft-tissue-card-tail"),
        Some(tr!("soft-tissue-card-tail-sub")),
        |ui| {
            changed |= switch_row(
                ui,
                p,
                "st_tail_on",
                tr!("soft-tissue-tail-enabled"),
                tr!("soft-tissue-tip-tail-enabled"),
                &mut s.tail.enabled,
                d.tail.enabled,
                0.0,
            );
            ui.add_enabled_ui(s.tail.enabled, |ui| {
                changed |= switch_row(
                    ui,
                    p,
                    "st_tail_self",
                    tr!("soft-tissue-tail-self"),
                    tr!("soft-tissue-tip-tail-self"),
                    &mut s.tail.self_body_collision,
                    d.tail.self_body_collision,
                    SUB_INDENT,
                );
                changed |= switch_row(
                    ui,
                    p,
                    "st_tail_world",
                    tr!("soft-tissue-tail-world"),
                    tr!("soft-tissue-tip-tail-world"),
                    &mut s.tail.world_collision,
                    d.tail.world_collision,
                    SUB_INDENT,
                );
                ui.add_enabled_ui(s.tail.world_collision, |ui| {
                    changed |= switch_row(
                        ui,
                        p,
                        "st_tail_seated",
                        tr!("soft-tissue-tail-seated"),
                        tr!("soft-tissue-tip-tail-seated"),
                        &mut s.tail.collide_objects_while_sitting,
                        d.tail.collide_objects_while_sitting,
                        SUB_INDENT * 1.75,
                    );
                });
                if advanced {
                    changed |= switch_row(
                        ui,
                        p,
                        "st_tail_oth",
                        tr!("soft-tissue-tail-others"),
                        tr!("soft-tissue-tip-tail-others"),
                        &mut s.tail.other_avatar_collision,
                        d.tail.other_avatar_collision,
                        SUB_INDENT,
                    );
                    changed |= switch_row(
                        ui,
                        p,
                        "st_tail_all",
                        tr!("soft-tissue-tail-all-avatars"),
                        tr!("soft-tissue-tip-tail-all-avatars"),
                        &mut s.tail.all_avatars,
                        d.tail.all_avatars,
                        SUB_INDENT,
                    );
                    changed |= switch_row(
                        ui,
                        p,
                        "st_tail_poser",
                        tr!("soft-tissue-tail-poser"),
                        tr!("soft-tissue-tip-tail-poser"),
                        &mut s.tail.active_in_poser,
                        d.tail.active_in_poser,
                        SUB_INDENT,
                    );
                }
                changed |= slider_row(
                    ui,
                    p,
                    "st_tail_stf",
                    tr!("soft-tissue-tail-stiffness"),
                    tr!("soft-tissue-tip-tail-stiffness"),
                    &mut s.tail.stiffness,
                    d.tail.stiffness,
                    0.10..=1.0,
                    0.02,
                    2,
                    "",
                );
                if advanced {
                    changed |= slider_row(
                        ui,
                        p,
                        "st_tail_dmp",
                        tr!("soft-tissue-tail-damping"),
                        tr!("soft-tissue-tip-tail-damping"),
                        &mut s.tail.damping,
                        d.tail.damping,
                        0.20..=0.98,
                        0.02,
                        2,
                        "",
                    );
                }
                changed |= slider_row_preview(
                    ui,
                    p,
                    "st_tail_rad",
                    tr!("soft-tissue-tail-radius"),
                    tr!("soft-tissue-tip-tail-radius"),
                    &mut s.tail.radius_scale,
                    d.tail.radius_scale,
                    0.40..=2.20,
                    0.05,
                    2,
                    "",
                    preview,
                    RingPreviewTarget::Tail,
                );
                if advanced {
                    changed |= slider_row(
                        ui,
                        p,
                        "st_tail_drp",
                        tr!("soft-tissue-tail-drape"),
                        tr!("soft-tissue-tip-tail-drape"),
                        &mut s.tail.gravity_drape,
                        d.tail.gravity_drape,
                        0.0..=1.0,
                        0.02,
                        2,
                        "",
                    );
                    changed |= slider_row(
                        ui,
                        p,
                        "st_tail_bnd",
                        tr!("soft-tissue-tail-max-bend"),
                        tr!("soft-tissue-tip-tail-max-bend"),
                        &mut s.tail.max_bend_deg,
                        d.tail.max_bend_deg,
                        20.0..=85.0,
                        1.0,
                        0,
                        tr!("soft-tissue-unit-deg-suffix"),
                    );
                }
            });
        },
    );
    changed
}

fn show_tab_contact(ui: &mut egui::Ui, p: &Palette, s: &mut SoftTissueSettings, d: &SoftTissueSettings) -> (bool, bool) {
    let mut changed = false;
    let mut edited = false;

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-sources"),
        Some(tr!("soft-tissue-card-sources-sub")),
        |ui| {
            changed |= switch_row(
                ui,
                p,
                "st_col",
                tr!("soft-tissue-collisions"),
                tr!("soft-tissue-tip-collisions"),
                &mut s.collisions_enabled,
                d.collisions_enabled,
                0.0,
            );
            ui.add_enabled_ui(s.collisions_enabled, |ui| {
                changed |= switch_row(
                    ui,
                    p,
                    "st_scol",
                    tr!("soft-tissue-self-collisions"),
                    tr!("soft-tissue-tip-self-collisions"),
                    &mut s.self_collisions,
                    d.self_collisions,
                    SUB_INDENT,
                );
                changed |= switch_row(
                    ui,
                    p,
                    "st_ocol",
                    tr!("soft-tissue-other-avatars"),
                    tr!("soft-tissue-tip-other-avatars"),
                    &mut s.other_avatar_collisions,
                    d.other_avatar_collisions,
                    SUB_INDENT,
                );
                changed |= switch_row(
                    ui,
                    p,
                    "st_wcol",
                    tr!("soft-tissue-world-objects"),
                    tr!("soft-tissue-tip-world-objects"),
                    &mut s.world_collisions,
                    d.world_collisions,
                    SUB_INDENT,
                );
            });
            edited |= slider_row(
                ui,
                p,
                "st_sup",
                tr!("soft-tissue-support-compression"),
                tr!("soft-tissue-tip-support-compression"),
                &mut s.support_compression,
                d.support_compression,
                0.0..=1.0,
                0.02,
                2,
                "",
            );
            changed |= switch_row(
                ui,
                p,
                "st_ac",
                tr!("soft-tissue-pose-anticlip"),
                tr!("soft-tissue-tip-pose-anticlip"),
                &mut s.pose_anticlip_enabled,
                d.pose_anticlip_enabled,
                0.0,
            );
            ui.add_enabled_ui(s.pose_anticlip_enabled, |ui| {
                changed |= slider_row(
                    ui,
                    p,
                    "st_acstr",
                    tr!("soft-tissue-pose-anticlip-strength"),
                    tr!("soft-tissue-tip-pose-anticlip-strength"),
                    &mut s.pose_anticlip_strength,
                    d.pose_anticlip_strength,
                    0.0..=1.5,
                    0.05,
                    2,
                    "",
                );
            });
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-backing"),
        Some(tr!("soft-tissue-card-backing-sub")),
        |ui| {
            ui.add_enabled_ui(s.collisions_enabled, |ui| {
                edited |= slider_row(
                    ui,
                    p,
                    "st_freepush",
                    tr!("soft-tissue-free-push"),
                    tr!("soft-tissue-tip-free-push"),
                    &mut s.free_push_ratio,
                    d.free_push_ratio,
                    0.40..=0.98,
                    0.02,
                    2,
                    "",
                );
                edited |= slider_row(
                    ui,
                    p,
                    "st_backsquish",
                    tr!("soft-tissue-backed-squish"),
                    tr!("soft-tissue-tip-backed-squish"),
                    &mut s.backed_squish_ratio,
                    d.backed_squish_ratio,
                    0.15..=0.85,
                    0.02,
                    2,
                    "",
                );
                edited |= slider_row(
                    ui,
                    p,
                    "st_cdeform",
                    tr!("soft-tissue-collision-deform"),
                    tr!("soft-tissue-tip-collision-deform"),
                    &mut s.collision_deform,
                    d.collision_deform,
                    0.0..=2.0,
                    0.02,
                    2,
                    "",
                );
                edited |= slider_row(
                    ui,
                    p,
                    "st_csoft",
                    tr!("soft-tissue-collision-softness"),
                    tr!("soft-tissue-tip-collision-softness"),
                    &mut s.collision_softness,
                    d.collision_softness,
                    SoftTissueSettings::COLLISION_SOFTNESS_RANGE,
                    0.02,
                    2,
                    "",
                );
                changed |= tier2_banner(ui, p, s);
                ui.add_enabled_ui(s.tier == SoftTissueTier::ModalRom, |ui| {
                    edited |= slider_row(
                        ui,
                        p,
                        "st_gpuind",
                        tr!("soft-tissue-gpu-indentation"),
                        tr!("soft-tissue-tip-gpu-indentation"),
                        &mut s.gpu_indentation,
                        d.gpu_indentation,
                        0.0..=2.0,
                        0.02,
                        2,
                        "",
                    );
                    edited |= slider_row(
                        ui,
                        p,
                        "st_gpurim",
                        tr!("soft-tissue-gpu-rim-bulge"),
                        tr!("soft-tissue-tip-gpu-rim-bulge"),
                        &mut s.gpu_rim_bulge,
                        d.gpu_rim_bulge,
                        0.0..=2.5,
                        0.05,
                        2,
                        "",
                    );
                });
            });
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-contact-model"),
        Some(tr!("soft-tissue-card-contact-model-sub")),
        |ui| {
            ui.add_enabled_ui(s.collisions_enabled, |ui| {
                changed |= slider_row(
                    ui,
                    p,
                    "st_chinge",
                    tr!("soft-tissue-collider-hinge-trim"),
                    tr!("soft-tissue-tip-collider-hinge-trim"),
                    &mut s.collider_hinge_trim,
                    d.collider_hinge_trim,
                    0.0..=0.65,
                    0.01,
                    2,
                    "",
                );
                ui.add_enabled_ui(s.tier == SoftTissueTier::ModalRom, |ui| {
                    changed |= switch_row(
                        ui,
                        p,
                        "st_cmid",
                        tr!("soft-tissue-soft-pair-midplane"),
                        tr!("soft-tissue-tip-soft-pair-midplane"),
                        &mut s.soft_pair_midplane,
                        d.soft_pair_midplane,
                        0.0,
                    );
                    edited |= slider_row(
                        ui,
                        p,
                        "st_cflat",
                        tr!("soft-tissue-contact-flatness"),
                        tr!("soft-tissue-tip-contact-flatness"),
                        &mut s.contact_flatness,
                        d.contact_flatness,
                        0.0..=5.0,
                        0.05,
                        2,
                        "",
                    );
                    edited |= slider_row(
                        ui,
                        p,
                        "st_ccomp",
                        tr!("soft-tissue-contact-compliance"),
                        tr!("soft-tissue-tip-contact-compliance"),
                        &mut s.contact_compliance,
                        d.contact_compliance,
                        0.2..=8.0,
                        0.05,
                        2,
                        "",
                    );
                    edited |= slider_row(
                        ui,
                        p,
                        "st_cbone",
                        tr!("soft-tissue-contact-bone-depth"),
                        tr!("soft-tissue-tip-contact-bone-depth"),
                        &mut s.contact_bone_depth,
                        d.contact_bone_depth,
                        0.5..=5.0,
                        0.05,
                        2,
                        "",
                    );
                    edited |= slider_row(
                        ui,
                        p,
                        "st_clat",
                        tr!("soft-tissue-contact-lateral-spread"),
                        tr!("soft-tissue-tip-contact-lateral-spread"),
                        &mut s.contact_lateral_spread,
                        d.contact_lateral_spread,
                        0.0..=5.0,
                        0.05,
                        2,
                        "",
                    );
                    edited |= slider_row(
                        ui,
                        p,
                        "st_cjreach",
                        tr!("soft-tissue-contact-joint-reach"),
                        tr!("soft-tissue-tip-contact-joint-reach"),
                        &mut s.contact_joint_reach,
                        d.contact_joint_reach,
                        0.0..=2.0,
                        0.02,
                        2,
                        "",
                    );
                    edited |= slider_row(
                        ui,
                        p,
                        "st_ccollar",
                        tr!("soft-tissue-contact-collar-suppress"),
                        tr!("soft-tissue-tip-contact-collar-suppress"),
                        &mut s.contact_collar_suppress,
                        d.contact_collar_suppress,
                        0.0..=2.0,
                        0.02,
                        2,
                        "",
                    );
                });
            });
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-zone-contact"),
        Some(tr!("soft-tissue-card-zone-contact-sub")),
        |ui| {
            ui.add_enabled_ui(s.collisions_enabled, |ui| {
                let tip = tr!("soft-tissue-tip-zone-contact-strength");
                for (id, label, z_en, val, def) in [
                    ("st_zc_chest", tr!("soft-tissue-zone-chest"), s.chest.enabled, &mut s.chest.contact_strength, d.chest.contact_strength),
                    ("st_zc_butt", tr!("soft-tissue-zone-butt"), s.butt.enabled, &mut s.butt.contact_strength, d.butt.contact_strength),
                    ("st_zc_belly", tr!("soft-tissue-zone-belly"), s.belly.enabled, &mut s.belly.contact_strength, d.belly.contact_strength),
                    ("st_zc_thighs", tr!("soft-tissue-zone-thighs"), s.thighs.enabled, &mut s.thighs.contact_strength, d.thighs.contact_strength),
                    ("st_zc_hips", tr!("soft-tissue-zone-hips"), s.hips.enabled, &mut s.hips.contact_strength, d.hips.contact_strength),
                    ("st_zc_uarms", tr!("soft-tissue-zone-upper-arms"), s.upper_arms.enabled, &mut s.upper_arms.contact_strength, d.upper_arms.contact_strength),
                    ("st_zc_calves", tr!("soft-tissue-zone-calves"), s.calves.enabled, &mut s.calves.contact_strength, d.calves.contact_strength),
                ] {
                    ui.add_enabled_ui(z_en, |ui| {
                        changed |= slider_row(ui, p, id, label, tip, val, def, 0.0..=2.0, 0.05, 2, "");
                    });
                }
            });
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-impacts"),
        Some(tr!("soft-tissue-card-impacts-sub")),
        |ui| {
            changed |= switch_row(
                ui,
                p,
                "st_imp",
                tr!("soft-tissue-impacts"),
                tr!("soft-tissue-tip-impacts"),
                &mut s.impacts_enabled,
                d.impacts_enabled,
                0.0,
            );
            ui.add_enabled_ui(s.impacts_enabled, |ui| {
                edited |= slider_row(
                    ui,
                    p,
                    "st_impstr",
                    tr!("soft-tissue-impact-strength"),
                    tr!("soft-tissue-tip-impact-strength"),
                    &mut s.impact_strength,
                    d.impact_strength,
                    0.0..=4.0,
                    0.05,
                    2,
                    "",
                );
                edited |= slider_row(
                    ui,
                    p,
                    "st_impthr",
                    tr!("soft-tissue-impact-threshold"),
                    tr!("soft-tissue-tip-impact-threshold"),
                    &mut s.impact_threshold,
                    d.impact_threshold,
                    0.15..=2.0,
                    0.05,
                    2,
                    "",
                );
            });
        },
    );

    section_card(
        ui,
        p,
        tr!("soft-tissue-card-ripples"),
        Some(tr!("soft-tissue-card-ripples-sub")),
        |ui| {
            changed |= tier2_banner(ui, p, s);
            ui.add_enabled_ui(s.tier == SoftTissueTier::ModalRom, |ui| {
                edited |= slider_row(
                    ui,
                    p,
                    "st_ripstr",
                    tr!("soft-tissue-ripple-strength"),
                    tr!("soft-tissue-tip-ripple-strength"),
                    &mut s.ripple_strength,
                    d.ripple_strength,
                    0.0..=3.50,
                    0.05,
                    2,
                    "",
                );
                edited |= slider_row(
                    ui,
                    p,
                    "st_ripdec",
                    tr!("soft-tissue-ripple-decay"),
                    tr!("soft-tissue-tip-ripple-decay"),
                    &mut s.ripple_decay,
                    d.ripple_decay,
                    2.0..=14.0,
                    0.25,
                    2,
                    "",
                );
            });
        },
    );

    section_card(ui, p, tr!("soft-tissue-card-tap"), Some(tr!("soft-tissue-card-tap-sub")), |ui| {
        changed |= switch_row(
            ui,
            p,
            "st_tap",
            tr!("soft-tissue-mouse-tap"),
            tr!("soft-tissue-tip-mouse-tap"),
            &mut s.mouse_tap_enabled,
            d.mouse_tap_enabled,
            0.0,
        );
        ui.add_enabled_ui(s.mouse_tap_enabled, |ui| {
            edited |= slider_row(
                ui,
                p,
                "st_tapstr",
                tr!("soft-tissue-tap-strength"),
                tr!("soft-tissue-tip-tap-strength"),
                &mut s.tap_strength,
                d.tap_strength,
                0.10..=4.0,
                0.05,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_taprad",
                tr!("soft-tissue-tap-radius"),
                tr!("soft-tissue-tip-tap-radius"),
                &mut s.tap_radius,
                d.tap_radius,
                0.025..=0.14,
                0.005,
                3,
                tr!("soft-tissue-unit-m-suffix"),
            );
        });
    });

    (changed, edited)
}

fn show_tab_body(ui: &mut egui::Ui, p: &Palette, s: &mut SoftTissueSettings, d: &SoftTissueSettings) -> (bool, bool) {
    let mut changed = false;
    let mut edited = false;
    ui.label(RichText::new(tr!("soft-tissue-zones-sub")).size(11.5).color(p.muted));
    ui.add_space(4.0);

    let cols_on = s.collisions_enabled;
    let chest_extra_dirty = (s.cleavage_closeness - d.cleavage_closeness).abs() > 1e-3 || (s.cleavage_lift - d.cleavage_lift).abs() > 1e-3;
    let mut cleav_edited = false;
    let (c, e) = body_part_card(
        ui,
        p,
        "chest",
        tr!("soft-tissue-zone-chest"),
        tr!("soft-tissue-tip-zone-chest"),
        &mut s.chest,
        &d.chest,
        chest_extra_dirty,
        |ui, _| {
            ui.add_enabled_ui(cols_on, |ui| {
                cleav_edited |= slider_row(
                    ui,
                    p,
                    "st_cleavclose",
                    tr!("soft-tissue-cleavage-closeness"),
                    tr!("soft-tissue-tip-cleavage-closeness"),
                    &mut s.cleavage_closeness,
                    d.cleavage_closeness,
                    0.35..=0.95,
                    0.02,
                    2,
                    "",
                );
                cleav_edited |= slider_row(
                    ui,
                    p,
                    "st_cleavlift",
                    tr!("soft-tissue-cleavage-lift"),
                    tr!("soft-tissue-tip-cleavage-lift"),
                    &mut s.cleavage_lift,
                    d.cleavage_lift,
                    0.0..=2.0,
                    0.05,
                    2,
                    "",
                );
            });
        },
    );
    changed |= c;
    edited |= e | cleav_edited;

    ui.add_space(5.0);
    let butt_extra_dirty = (s.glute_bridge - d.glute_bridge).abs() > 1e-3;
    let mut butt_extra_edited = false;
    let (c, e) = body_part_card(
        ui,
        p,
        "butt",
        tr!("soft-tissue-zone-butt"),
        tr!("soft-tissue-tip-zone-butt"),
        &mut s.butt,
        &d.butt,
        butt_extra_dirty,
        |ui, enabled| {
            ui.add_enabled_ui(enabled, |ui| {
                butt_extra_edited |= slider_row(
                    ui,
                    p,
                    "st_gbridge",
                    tr!("soft-tissue-glute-bridge"),
                    tr!("soft-tissue-tip-glute-bridge"),
                    &mut s.glute_bridge,
                    d.glute_bridge,
                    0.0..=1.0,
                    0.05,
                    2,
                    "",
                );
            });
        },
    );
    changed |= c;
    edited |= e | butt_extra_edited;
    ui.add_space(5.0);
    let (c, e) = body_part_card(
        ui,
        p,
        "belly",
        tr!("soft-tissue-zone-belly"),
        tr!("soft-tissue-tip-zone-belly"),
        &mut s.belly,
        &d.belly,
        false,
        |_, _| {},
    );
    changed |= c;
    edited |= e;
    ui.add_space(5.0);
    let (c, e) = body_part_card(
        ui,
        p,
        "thighs",
        tr!("soft-tissue-zone-thighs"),
        tr!("soft-tissue-tip-zone-thighs"),
        &mut s.thighs,
        &d.thighs,
        false,
        |_, _| {},
    );
    changed |= c;
    edited |= e;
    ui.add_space(5.0);
    let (c, e) = body_part_card(
        ui,
        p,
        "hips",
        tr!("soft-tissue-zone-hips"),
        tr!("soft-tissue-tip-zone-hips"),
        &mut s.hips,
        &d.hips,
        false,
        |_, _| {},
    );
    changed |= c;
    edited |= e;
    ui.add_space(5.0);
    let (c, e) = body_part_card(
        ui,
        p,
        "upper_arms",
        tr!("soft-tissue-zone-upper-arms"),
        tr!("soft-tissue-tip-zone-upper-arms"),
        &mut s.upper_arms,
        &d.upper_arms,
        false,
        |_, _| {},
    );
    changed |= c;
    edited |= e;
    ui.add_space(5.0);
    let (c, e) = body_part_card(
        ui,
        p,
        "calves",
        tr!("soft-tissue-zone-calves"),
        tr!("soft-tissue-tip-zone-calves"),
        &mut s.calves,
        &d.calves,
        false,
        |_, _| {},
    );
    changed |= c;
    edited |= e;
    ui.add_space(6.0);
    let male_dirty = (s.male_pec_inertia - d.male_pec_inertia).abs() > 1e-3
        || (s.male_stiffness_scale - d.male_stiffness_scale).abs() > 1e-3
        || (s.male_amplitude_scale - d.male_amplitude_scale).abs() > 1e-3;
    widgets::surface(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        let dot_y = ui.cursor().top() + 12.0;
        let dot_x = ui.max_rect().right() - 8.0;
        widgets::collapsing(ui, p, "st_male_card", tr!("soft-tissue-card-male"), false, |ui| {
            ui.label(RichText::new(tr!("soft-tissue-card-male-sub")).size(11.5).color(p.muted));
            ui.add_space(2.0);
            edited |= slider_row(
                ui,
                p,
                "st_mpec",
                tr!("soft-tissue-male-pec"),
                tr!("soft-tissue-tip-male-pec"),
                &mut s.male_pec_inertia,
                d.male_pec_inertia,
                0.0..=1.0,
                0.01,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_mstf",
                tr!("soft-tissue-male-stiffness"),
                tr!("soft-tissue-tip-male-stiffness"),
                &mut s.male_stiffness_scale,
                d.male_stiffness_scale,
                0.5..=3.0,
                0.05,
                2,
                "",
            );
            edited |= slider_row(
                ui,
                p,
                "st_mamp",
                tr!("soft-tissue-male-amplitude"),
                tr!("soft-tissue-tip-male-amplitude"),
                &mut s.male_amplitude_scale,
                d.male_amplitude_scale,
                0.0..=1.5,
                0.01,
                2,
                "",
            );
        });
        if male_dirty {
            ui.painter().circle_filled(pos2(dot_x, dot_y), 3.0, p.violet_light);
        }
    });

    ui.add_space(5.0);
    let groin_extra_dirty =
        (s.groin_pose_stiffness - d.groin_pose_stiffness).abs() > 1e-3 || (s.groin_base_pendulum - d.groin_base_pendulum).abs() > 1e-3;
    let mut groin_extra_edited = false;
    let (c, e) = body_part_card(
        ui,
        p,
        "groin",
        tr!("soft-tissue-zone-groin"),
        tr!("soft-tissue-tip-zone-groin"),
        &mut s.groin,
        &d.groin,
        groin_extra_dirty,
        |ui, enabled| {
            ui.add_enabled_ui(enabled, |ui| {
                groin_extra_edited |= slider_row(
                    ui,
                    p,
                    "st_groin_pstf",
                    tr!("soft-tissue-groin-pose-stiffness"),
                    tr!("soft-tissue-tip-groin-pose-stiffness"),
                    &mut s.groin_pose_stiffness,
                    d.groin_pose_stiffness,
                    0.0..=2.0,
                    0.05,
                    2,
                    "",
                );
                groin_extra_edited |= slider_row(
                    ui,
                    p,
                    "st_groin_base",
                    tr!("soft-tissue-groin-base-pendulum"),
                    tr!("soft-tissue-tip-groin-base-pendulum"),
                    &mut s.groin_base_pendulum,
                    d.groin_base_pendulum,
                    0.0..=2.0,
                    0.05,
                    2,
                    "",
                );
            });
        },
    );
    changed |= c;
    edited |= e | groin_extra_edited;

    (changed, edited)
}

fn show_tab_face(ui: &mut egui::Ui, p: &Palette, s: &mut SoftTissueSettings, d: &SoftTissueSettings) -> (bool, bool) {
    let mut changed = false;
    let mut edited = false;
    ui.label(RichText::new(tr!("soft-tissue-face-sub")).size(11.5).color(p.muted));
    ui.add_space(4.0);
    changed |= tier2_banner(ui, p, s);
    let tier2 = s.tier == SoftTissueTier::ModalRom;

    section_card(ui, p, tr!("soft-tissue-card-face-master"), None, |ui| {
        ui.add_enabled_ui(tier2, |ui| {
            changed |= switch_row(
                ui,
                p,
                "st_face_on",
                tr!("soft-tissue-face-enabled"),
                tr!("soft-tissue-tip-face-enabled"),
                &mut s.face_enabled,
                d.face_enabled,
                0.0,
            );
            ui.add_enabled_ui(s.face_enabled, |ui| {
                changed |= switch_row(
                    ui,
                    p,
                    "st_ftap",
                    tr!("soft-tissue-face-tap"),
                    tr!("soft-tissue-tip-face-tap"),
                    &mut s.face_tap_enabled,
                    d.face_tap_enabled,
                    0.0,
                );
                ui.add_enabled_ui(s.face_tap_enabled, |ui| {
                    edited |= slider_row(
                        ui,
                        p,
                        "st_ftapstr",
                        tr!("soft-tissue-face-tap-strength"),
                        tr!("soft-tissue-tip-face-tap-strength"),
                        &mut s.face_tap_strength,
                        d.face_tap_strength,
                        0.10..=4.0,
                        0.05,
                        2,
                        "",
                    );
                });
            });
        });
    });

    ui.add_enabled_ui(tier2 && s.face_enabled, |ui| {
        let (c, e) = body_part_card(
            ui,
            p,
            "cheeks",
            tr!("soft-tissue-zone-cheeks"),
            tr!("soft-tissue-tip-zone-cheeks"),
            &mut s.cheeks,
            &d.cheeks,
            false,
            |_, _| {},
        );
        changed |= c;
        edited |= e;
        ui.add_space(5.0);

        let lip_extra_dirty = s.lip_press_enabled != d.lip_press_enabled
            || (s.lip_press_strength - d.lip_press_strength).abs() > 1e-3
            || (s.lip_press_margin - d.lip_press_margin).abs() > 1e-3;
        let mut lip_extra_changed = false;
        let mut lip_extra_edited = false;
        let (c, e) = body_part_card(
            ui,
            p,
            "lips",
            tr!("soft-tissue-zone-lips"),
            tr!("soft-tissue-tip-zone-lips"),
            &mut s.lips,
            &d.lips,
            lip_extra_dirty,
            |ui, lips_on| {
                ui.add_enabled_ui(lips_on, |ui| {
                    lip_extra_changed |= switch_row(
                        ui,
                        p,
                        "st_lpress",
                        tr!("soft-tissue-lip-press"),
                        tr!("soft-tissue-tip-lip-press"),
                        &mut s.lip_press_enabled,
                        d.lip_press_enabled,
                        0.0,
                    );
                    ui.add_enabled_ui(s.lip_press_enabled, |ui| {
                        lip_extra_edited |= slider_row(
                            ui,
                            p,
                            "st_lpstr",
                            tr!("soft-tissue-lip-press-strength"),
                            tr!("soft-tissue-tip-lip-press-strength"),
                            &mut s.lip_press_strength,
                            d.lip_press_strength,
                            0.0..=4.0,
                            0.05,
                            2,
                            "",
                        );
                        lip_extra_edited |= slider_row(
                            ui,
                            p,
                            "st_lpmar",
                            tr!("soft-tissue-lip-press-margin"),
                            tr!("soft-tissue-tip-lip-press-margin"),
                            &mut s.lip_press_margin,
                            d.lip_press_margin,
                            0.0..=1.0,
                            0.02,
                            2,
                            "",
                        );
                    });
                });
            },
        );
        changed |= c | lip_extra_changed;
        edited |= e | lip_extra_edited;

        ui.add_space(5.0);
        let (c, e) = body_part_card(
            ui,
            p,
            "nose",
            tr!("soft-tissue-zone-nose"),
            tr!("soft-tissue-tip-zone-nose"),
            &mut s.nose,
            &d.nose,
            false,
            |_, _| {},
        );
        changed |= c;
        edited |= e;
        ui.add_space(5.0);
        let (c, e) = body_part_card(
            ui,
            p,
            "ears",
            tr!("soft-tissue-zone-ears"),
            tr!("soft-tissue-tip-zone-ears"),
            &mut s.ears,
            &d.ears,
            false,
            |_, _| {},
        );
        changed |= c;
        edited |= e;
    });

    (changed, edited)
}

fn show_tab_fit(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut SoftTissueSettings,
    d: &SoftTissueSettings,
    preview: &mut RingPreviewPick,
    pin_rings: &mut bool,
) -> bool {
    let mut changed = false;

    widgets::surface(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new(tr!("soft-tissue-fit-sub")).size(11.5).color(p.muted));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            with_tip(
                widgets::checkbox(ui, p, pin_rings, tr!("soft-tissue-pin-rings")),
                tr!("soft-tissue-tip-pin-rings"),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let reset_fit_btn = widgets::action_button(
                    ui,
                    p,
                    "restore",
                    tr!("soft-tissue-reset-fit"),
                    ActionKind::Flat,
                    Vec2::new(0.0, 24.0),
                );
                if with_tip(reset_fit_btn, tr!("soft-tissue-tip-reset-fit")).clicked() {
                    s.reset_fit();
                    changed = true;
                }
            });
        });
    });

    ui.add_space(6.0);

    section_card(ui, p, tr!("soft-tissue-card-fit"), Some(tr!("soft-tissue-card-fit-sub")), |ui| {
        changed |= slider_row_preview(
            ui,
            p,
            "st_cclear",
            tr!("soft-tissue-collision-clearance"),
            tr!("soft-tissue-tip-collision-clearance"),
            &mut s.collision_clearance,
            d.collision_clearance,
            0.35..=1.60,
            0.02,
            2,
            "",
            preview,
            RingPreviewTarget::AllClearance,
        );
        changed |= slider_row_preview(
            ui,
            p,
            "st_armscale",
            tr!("soft-tissue-arm-collider-scale"),
            tr!("soft-tissue-tip-arm-collider-scale"),
            &mut s.arm_collider_scale,
            d.arm_collider_scale,
            0.50..=1.60,
            0.02,
            2,
            "",
            preview,
            RingPreviewTarget::ArmColliders,
        );
        changed |= slider_row_preview(
            ui,
            p,
            "st_thighscale",
            tr!("soft-tissue-thigh-collider-scale"),
            tr!("soft-tissue-tip-thigh-collider-scale"),
            &mut s.thigh_collider_scale,
            d.thigh_collider_scale,
            0.50..=1.60,
            0.02,
            2,
            "",
            preview,
            RingPreviewTarget::ThighColliders,
        );
        changed |= slider_row_preview(
            ui,
            p,
            "st_acmar",
            tr!("soft-tissue-pose-anticlip-margin"),
            tr!("soft-tissue-tip-pose-anticlip-margin"),
            &mut s.pose_anticlip_margin,
            d.pose_anticlip_margin,
            0.40..=0.90,
            0.02,
            2,
            "",
            preview,
            RingPreviewTarget::AntiClipCore,
        );
        changed |= slider_row_preview(
            ui,
            p,
            "st_eyeshield",
            tr!("soft-tissue-eye-shield"),
            tr!("soft-tissue-tip-eye-shield"),
            &mut s.face_eye_shield_scale,
            d.face_eye_shield_scale,
            0.70..=1.60,
            0.02,
            2,
            "",
            preview,
            RingPreviewTarget::EyeShield,
        );
        changed |= slider_row_preview(
            ui,
            p,
            "st_groin_len",
            tr!("soft-tissue-groin-length"),
            tr!("soft-tissue-tip-groin-length"),
            &mut s.groin_length_scale,
            d.groin_length_scale,
            0.50..=2.00,
            0.02,
            2,
            "",
            preview,
            RingPreviewTarget::Groin,
        );
        changed |= slider_row_preview(
            ui,
            p,
            "st_fit_tail_rad",
            tr!("soft-tissue-tail-radius"),
            tr!("soft-tissue-tip-tail-radius"),
            &mut s.tail.radius_scale,
            d.tail.radius_scale,
            0.40..=2.20,
            0.05,
            2,
            "",
            preview,
            RingPreviewTarget::Tail,
        );
    });

    ui.label(RichText::new(tr!("soft-tissue-fit-body")).strong().color(p.ink));
    ui.add_space(3.0);
    changed |= fit_part_card(
        ui,
        p,
        "chest",
        tr!("soft-tissue-zone-chest"),
        &mut s.chest,
        &d.chest,
        8.0,
        preview,
        RingPreviewTarget::Chest,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "butt",
        tr!("soft-tissue-zone-butt"),
        &mut s.butt,
        &d.butt,
        8.0,
        preview,
        RingPreviewTarget::Butt,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "belly",
        tr!("soft-tissue-zone-belly"),
        &mut s.belly,
        &d.belly,
        8.0,
        preview,
        RingPreviewTarget::Belly,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "thighs",
        tr!("soft-tissue-zone-thighs"),
        &mut s.thighs,
        &d.thighs,
        8.0,
        preview,
        RingPreviewTarget::Thighs,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "hips",
        tr!("soft-tissue-zone-hips"),
        &mut s.hips,
        &d.hips,
        8.0,
        preview,
        RingPreviewTarget::Hips,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "upper_arms",
        tr!("soft-tissue-zone-upper-arms"),
        &mut s.upper_arms,
        &d.upper_arms,
        8.0,
        preview,
        RingPreviewTarget::UpperArms,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "calves",
        tr!("soft-tissue-zone-calves"),
        &mut s.calves,
        &d.calves,
        8.0,
        preview,
        RingPreviewTarget::Calves,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "groin",
        tr!("soft-tissue-zone-groin"),
        &mut s.groin,
        &d.groin,
        8.0,
        preview,
        RingPreviewTarget::Groin,
    );

    ui.add_space(6.0);
    ui.label(RichText::new(tr!("soft-tissue-fit-face")).strong().color(p.ink));
    ui.add_space(3.0);
    changed |= fit_part_card(
        ui,
        p,
        "cheeks",
        tr!("soft-tissue-zone-cheeks"),
        &mut s.cheeks,
        &d.cheeks,
        3.0,
        preview,
        RingPreviewTarget::Cheeks,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "lips",
        tr!("soft-tissue-zone-lips"),
        &mut s.lips,
        &d.lips,
        3.0,
        preview,
        RingPreviewTarget::Lips,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "nose",
        tr!("soft-tissue-zone-nose"),
        &mut s.nose,
        &d.nose,
        3.0,
        preview,
        RingPreviewTarget::Nose,
    );
    ui.add_space(4.0);
    changed |= fit_part_card(
        ui,
        p,
        "ears",
        tr!("soft-tissue-zone-ears"),
        &mut s.ears,
        &d.ears,
        3.0,
        preview,
        RingPreviewTarget::Ears,
    );

    changed
}

fn tier_row(ui: &mut egui::Ui, p: &Palette, s: &mut SoftTissueSettings, d: &SoftTissueSettings) -> bool {
    let modified = s.tier != d.tier;
    let mut reset = false;
    let mut changed = false;
    pref_row(
        ui,
        p,
        "st_tier",
        tr!("ui-options-soft-tissue-tier"),
        tr!("soft-tissue-tip-tier"),
        0.0,
        224.0,
        26.0,
        modified,
        &mut reset,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let mut idx = usize::from(s.tier == SoftTissueTier::ModalRom);
            if widgets::segmented(
                ui,
                p,
                &mut idx,
                &[
                    (tr!("ui-options-soft-tissue-tier-bone"), true),
                    (tr!("ui-options-soft-tissue-tier-rom"), true),
                ],
            ) {
                s.tier = if idx == 1 {
                    SoftTissueTier::ModalRom
                } else {
                    SoftTissueTier::EnhancedBone
                };
                changed = true;
            }
        },
    );
    if reset {
        s.tier = d.tier;
        changed = true;
    }
    changed
}

fn tier2_banner(ui: &mut egui::Ui, p: &Palette, s: &mut SoftTissueSettings) -> bool {
    if s.tier == SoftTissueTier::ModalRom {
        return false;
    }
    let mut changed = false;
    ui.add_space(2.0);
    ui.label(RichText::new(tr!("soft-tissue-tier2-note")).size(11.5).color(p.muted));
    ui.add_space(2.0);
    if widgets::flat_button(ui, p, tr!("soft-tissue-tier2-enable")).clicked() {
        s.tier = SoftTissueTier::ModalRom;
        changed = true;
    }
    ui.add_space(4.0);
    changed
}

fn section_card(ui: &mut egui::Ui, p: &Palette, title: &str, subtitle: Option<&str>, body: impl FnOnce(&mut egui::Ui)) {
    widgets::surface(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new(title).strong().color(p.ink));
        if let Some(sub) = subtitle {
            ui.label(RichText::new(sub).size(11.5).color(p.muted));
        }
        ui.add_space(4.0);
        body(ui);
    });
    ui.add_space(6.0);
}

#[allow(clippy::too_many_arguments)]
fn body_part_card(
    ui: &mut egui::Ui,
    p: &Palette,
    id: &str,
    title: &str,
    tip: &str,
    z: &mut ZoneTuning,
    dz: &ZoneTuning,
    extra_dirty: bool,
    extra: impl FnOnce(&mut egui::Ui, bool),
) -> (bool, bool) {
    let mut extra = Some(extra);
    body_part_card_impl(ui, p, id, title, tip, z, dz, extra_dirty, &mut |ui, enabled| {
        if let Some(f) = extra.take() {
            f(ui, enabled);
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn body_part_card_impl(
    ui: &mut egui::Ui,
    p: &Palette,
    id: &str,
    title: &str,
    tip: &str,
    z: &mut ZoneTuning,
    dz: &ZoneTuning,
    extra_dirty: bool,
    extra: &mut dyn FnMut(&mut egui::Ui, bool),
) -> (bool, bool) {
    let mut changed = false;
    let mut edited = false;
    let dirty = extra_dirty
        || z.enabled != dz.enabled
        || (z.strength - dz.strength).abs() > 1e-3
        || (z.stiffness - dz.stiffness).abs() > 1e-3
        || (z.damping - dz.damping).abs() > 1e-3;
    let header = if z.enabled || id == "groin" {
        title.to_owned()
    } else {
        format!("{title} ({})", tr!("ui-options-soft-tissue-off"))
    };
    widgets::surface(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        let dot_y = ui.cursor().top() + 12.0;
        let dot_x = ui.max_rect().right() - 8.0;
        widgets::collapsing(ui, p, (id, "body_part_hdr"), &header, false, |ui| {
            changed |= switch_row(
                ui,
                p,
                (id, "en"),
                tr!("soft-tissue-zone-enabled"),
                tip,
                &mut z.enabled,
                dz.enabled,
                0.0,
            );
            ui.add_enabled_ui(z.enabled, |ui| {
                edited |= slider_row(
                    ui,
                    p,
                    (id, "str"),
                    tr!("soft-tissue-zone-strength"),
                    tr!("soft-tissue-tip-zone-strength"),
                    &mut z.strength,
                    dz.strength,
                    0.0..=4.0,
                    0.05,
                    2,
                    "",
                );
                edited |= slider_row(
                    ui,
                    p,
                    (id, "stf"),
                    tr!("soft-tissue-zone-stiffness"),
                    tr!("soft-tissue-tip-zone-stiffness"),
                    &mut z.stiffness,
                    dz.stiffness,
                    0.2..=4.0,
                    0.05,
                    2,
                    "",
                );
                edited |= slider_row(
                    ui,
                    p,
                    (id, "dmp"),
                    tr!("soft-tissue-zone-damping"),
                    tr!("soft-tissue-tip-zone-damping"),
                    &mut z.damping,
                    dz.damping,
                    0.2..=4.0,
                    0.05,
                    2,
                    "",
                );
                extra(ui, z.enabled);
            });
        });
        if dirty {
            ui.painter().circle_filled(pos2(dot_x, dot_y), 3.0, p.violet_light);
        }
    });
    (changed, edited)
}

#[allow(clippy::too_many_arguments)]
fn fit_part_card(
    ui: &mut egui::Ui,
    p: &Palette,
    id: &str,
    title: &str,
    z: &mut ZoneTuning,
    dz: &ZoneTuning,
    max_cm: f32,
    preview: &mut RingPreviewPick,
    ring_target: RingPreviewTarget,
) -> bool {
    let mut changed = false;
    let dirty = (z.contact_radius_scale - dz.contact_radius_scale).abs() > 1e-3
        || z.offset.iter().zip(dz.offset.iter()).any(|(a, b)| (a - b).abs() > 1e-4);
    let card_rect = ui
        .scope(|ui| {
            widgets::surface(ui, p, |ui| {
                ui.set_min_width(ui.available_width());
                let dot_y = ui.cursor().top() + 12.0;
                let dot_x = ui.max_rect().right() - 8.0;
                widgets::collapsing(ui, p, (id, "fit_part_hdr"), title, false, |ui| {
                    changed |= slider_row_preview(
                        ui,
                        p,
                        (id, "crad"),
                        tr!("soft-tissue-zone-contact-size"),
                        tr!("soft-tissue-tip-zone-contact-size"),
                        &mut z.contact_radius_scale,
                        dz.contact_radius_scale,
                        0.50..=1.60,
                        0.02,
                        2,
                        "",
                        preview,
                        ring_target,
                    );
                    ui.add_space(2.0);
                    ui.label(RichText::new(tr!("soft-tissue-zone-offset")).size(11.5).color(p.muted));
                    let mut x_cm = z.offset[0] * 100.0;
                    let mut y_cm = z.offset[1] * 100.0;
                    let mut z_cm = z.offset[2] * 100.0;
                    if slider_row_preview(
                        ui,
                        p,
                        (id, "off_x"),
                        tr!("soft-tissue-offset-fwd"),
                        tr!("soft-tissue-tip-offset-fwd"),
                        &mut x_cm,
                        dz.offset[0] * 100.0,
                        -max_cm..=max_cm,
                        0.1,
                        1,
                        tr!("soft-tissue-unit-cm-suffix"),
                        preview,
                        ring_target,
                    ) {
                        z.offset[0] = (x_cm / 100.0).clamp(-0.08, 0.08);
                        changed = true;
                    }
                    if slider_row_preview(
                        ui,
                        p,
                        (id, "off_y"),
                        tr!("soft-tissue-offset-out"),
                        tr!("soft-tissue-tip-offset-out"),
                        &mut y_cm,
                        dz.offset[1] * 100.0,
                        -max_cm..=max_cm,
                        0.1,
                        1,
                        tr!("soft-tissue-unit-cm-suffix"),
                        preview,
                        ring_target,
                    ) {
                        z.offset[1] = (y_cm / 100.0).clamp(-0.08, 0.08);
                        changed = true;
                    }
                    if slider_row_preview(
                        ui,
                        p,
                        (id, "off_z"),
                        tr!("soft-tissue-offset-up"),
                        tr!("soft-tissue-tip-offset-up"),
                        &mut z_cm,
                        dz.offset[2] * 100.0,
                        -max_cm..=max_cm,
                        0.1,
                        1,
                        tr!("soft-tissue-unit-cm-suffix"),
                        preview,
                        ring_target,
                    ) {
                        z.offset[2] = (z_cm / 100.0).clamp(-0.08, 0.08);
                        changed = true;
                    }
                });
                if dirty {
                    ui.painter().circle_filled(pos2(dot_x, dot_y), 3.0, p.violet_light);
                }
            });
        })
        .response
        .rect;
    let vis = ui.clip_rect().intersect(card_rect);
    if vis.is_positive() && ui.rect_contains_pointer(vis) {
        preview.hover = Some(ring_target);
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn pref_row(
    ui: &mut egui::Ui,
    p: &Palette,
    id: impl egui::AsIdSalt,
    label: &str,
    tip: &str,
    indent: f32,
    ctrl_w: f32,
    ctrl_h: f32,
    modified: bool,
    reset_clicked: &mut bool,
    ctrl_layout: egui::Layout,
    body: impl FnOnce(&mut egui::Ui),
) -> Rect {
    let row_id = ui.make_persistent_id(id);
    let avail = ui.available_width().max(180.0);
    let left_pad = indent + GUTTER;
    let usable = (avail - left_pad - EDGE).max(120.0);
    let below = usable < ctrl_w + 100.0;
    let label_w = if below { usable } else { (usable - ctrl_w - 10.0).max(80.0) };

    let font = egui::TextStyle::Body.resolve(ui.style());
    let ink = if ui.is_enabled() { p.ink } else { p.muted };
    let galley = ui.fonts_mut(|f| f.layout(label.to_owned(), font, ink, label_w));
    let text_h = galley.size().y;
    let row_h = if below {
        text_h + 4.0 + ctrl_h + 10.0
    } else {
        text_h.max(ctrl_h) + 8.0
    }
    .max(ROW_MIN_H);

    let bg = ui.painter().add(Shape::Noop);
    let (row_rect, _) = ui.allocate_exact_size(vec2(avail, row_h), Sense::hover());

    let left = row_rect.left() + left_pad;
    let right = row_rect.right() - EDGE;
    let label_pos = if below {
        pos2(left, row_rect.top() + 5.0)
    } else {
        pos2(left, row_rect.center().y - text_h * 0.5)
    };
    let label_rect = Rect::from_min_size(label_pos, galley.size());

    let vis = ui.clip_rect().intersect(row_rect);
    if ui.is_enabled() && vis.is_positive() && ui.rect_contains_pointer(vis) {
        let radius = ui.visuals().widgets.inactive.corner_radius;
        ui.painter()
            .set(bg, Shape::rect_filled(row_rect, radius, p.raised.gamma_multiply(0.35)));
    }

    ui.painter().galley(label_pos, galley, ink);
    if !tip.is_empty() {
        with_tip(ui.interact(label_rect, row_id.with("lbl"), Sense::hover()), tip);
    }

    if modified {
        let dot_center = pos2(row_rect.left() + indent + GUTTER * 0.5 + 1.0, label_rect.center().y);
        if ui.is_enabled() {
            let dot = Rect::from_center_size(dot_center, Vec2::splat(16.0));
            let resp = ui
                .interact(dot, row_id.with("reset"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tr!("ui-options-modified-reset"));
            if resp.hovered() {
                widgets::paint_glyph(ui.painter(), "restore", dot.center(), 13.0, p.violet_light);
            } else {
                ui.painter().circle_filled(dot.center(), 3.0, p.violet_light);
            }
            if resp.clicked() {
                *reset_clicked = true;
            }
        } else {
            ui.painter().circle_filled(dot_center, 3.0, p.violet_light.gamma_multiply(0.4));
        }
    }

    let ctrl_rect = if below {
        Rect::from_min_size(pos2(left, label_rect.bottom() + 4.0), vec2(right - left, ctrl_h))
    } else {
        Rect::from_min_size(pos2(right - ctrl_w, row_rect.center().y - ctrl_h * 0.5), vec2(ctrl_w, ctrl_h))
    };
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(row_id.with("ctrl"))
            .max_rect(ctrl_rect)
            .layout(ctrl_layout),
    );
    child.spacing_mut().item_spacing = vec2(6.0, 4.0);
    if !ui.is_enabled() {
        child.disable();
    }
    body(&mut child);

    row_rect
}

fn with_tip(resp: egui::Response, tip: &str) -> egui::Response {
    resp.on_hover_text(tip).on_disabled_hover_text(tip)
}

#[allow(clippy::too_many_arguments)]
fn switch_row(
    ui: &mut egui::Ui,
    p: &Palette,
    id: impl egui::AsIdSalt,
    label: &str,
    tip: &str,
    on: &mut bool,
    default_val: bool,
    indent: f32,
) -> bool {
    let mut changed = false;
    let mut reset = false;
    pref_row(
        ui,
        p,
        id,
        label,
        tip,
        indent,
        SWITCH_CTRL_W,
        24.0,
        *on != default_val,
        &mut reset,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            changed = with_tip(widgets::switch(ui, p, on), tip).changed();
        },
    );
    if reset {
        *on = default_val;
        changed = true;
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn slider_row(
    ui: &mut egui::Ui,
    p: &Palette,
    id: impl egui::AsIdSalt,
    label: &str,
    tip: &str,
    value: &mut f32,
    default_val: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f64,
    decimals: usize,
    suffix: &str,
) -> bool {
    slider_row_impl(ui, p, id, label, tip, value, default_val, range, step, decimals, suffix, None)
}

#[allow(clippy::too_many_arguments)]
fn slider_row_preview(
    ui: &mut egui::Ui,
    p: &Palette,
    id: impl egui::AsIdSalt,
    label: &str,
    tip: &str,
    value: &mut f32,
    default_val: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f64,
    decimals: usize,
    suffix: &str,
    preview: &mut RingPreviewPick,
    target: RingPreviewTarget,
) -> bool {
    slider_row_impl(
        ui,
        p,
        id,
        label,
        tip,
        value,
        default_val,
        range,
        step,
        decimals,
        suffix,
        Some((preview, target)),
    )
}

#[allow(clippy::too_many_arguments)]
fn slider_row_impl(
    ui: &mut egui::Ui,
    p: &Palette,
    id: impl egui::AsIdSalt,
    label: &str,
    tip: &str,
    value: &mut f32,
    default_val: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f64,
    decimals: usize,
    suffix: &str,
    preview: Option<(&mut RingPreviewPick, RingPreviewTarget)>,
) -> bool {
    let mut changed = false;
    let mut reset = false;
    let mut hovered = false;
    let mut dragged = false;
    let tol = (step as f32 * 0.25).max(1e-4);
    let modified = (*value - default_val).abs() > tol;

    let ctrl_w = SLIDER_W + 10.0 + NUMBER_W;
    let row_rect = pref_row(
        ui,
        p,
        id,
        label,
        tip,
        0.0,
        ctrl_w,
        24.0,
        modified,
        &mut reset,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - NUMBER_W - 8.0).clamp(80.0, SLIDER_W);
            ui.spacing_mut().interact_size.x = NUMBER_W;
            let slider = egui::Slider::new(value, range)
                .suffix(suffix)
                .custom_parser(aurora_i18n::parse_number)
                .max_decimals(decimals)
                .step_by(step)
                .trailing_fill(true);
            let resp = with_tip(ui.add(widgets::restricted_number(slider, TextPolicy::Decimal)), tip);
            changed = resp.changed();
            hovered = resp.hovered();
            dragged = resp.dragged() || resp.has_focus();
        },
    );

    if reset {
        *value = default_val;
        changed = true;
    }

    if let Some((pick, target)) = preview {
        let vis = ui.clip_rect().intersect(row_rect);
        if vis.is_positive() && ui.rect_contains_pointer(vis) {
            hovered = true;
        }
        if dragged {
            pick.active = Some(target);
        } else if hovered {
            pick.hover = Some(target);
        }
    }
    changed
}

fn scope_label(scope: SoftTissueScope) -> &'static str {
    match scope {
        SoftTissueScope::Off => tr!("ui-options-soft-tissue-off"),
        SoftTissueScope::SelfOnly => tr!("ui-options-soft-tissue-self"),
        SoftTissueScope::FriendsOnly => tr!("ui-options-soft-tissue-friends"),
        SoftTissueScope::AllAvatars => tr!("ui-options-soft-tissue-all"),
    }
}

fn preset_label(preset: SoftTissuePreset) -> &'static str {
    match preset {
        SoftTissuePreset::Custom => tr!("soft-tissue-preset-custom"),
        SoftTissuePreset::SlFaithfulPlus => tr!("soft-tissue-preset-sl-plus"),
        SoftTissuePreset::Natural => tr!("soft-tissue-preset-natural"),
        SoftTissuePreset::Athletic => tr!("soft-tissue-preset-athletic"),
        SoftTissuePreset::Soft => tr!("soft-tissue-preset-soft"),
        SoftTissuePreset::Structured => tr!("soft-tissue-preset-structured"),
    }
}
