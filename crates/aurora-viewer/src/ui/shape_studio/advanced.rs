//! The Shape Studio's Advanced Deformation tab, in the Studio's own look:
//! the Standard / Advanced switch above a category's sliders, the unlock
//! dialog, the Advanced sliders (−100..100, the value field, a reset per
//! slider), the On / Off switch beside the category's name, the symmetry
//! switch, the resets of the category and of everything, the notice of
//! shared joints, the state of the save and its fee dialog. The logic is
//! `shape_editor::deform`.

use super::{pictogram, tag};
use crate::shape_editor::{
    State,
    deform::{catalog, save::Stage, session::FeeAnswer},
    studio::Cat,
};
use crate::theme::Palette;
use crate::ui::widgets::{self, ActionKind};
use egui::{Id, Pos2, Rect, RichText, Sense, Vec2};

/// The Standard / Advanced switch of a category. Returns true when the
/// Advanced tab is shown.
pub fn tabs(ui: &mut egui::Ui, p: &Palette, st: &mut State, cat: Cat) -> bool {
    if catalog::of(cat).is_empty() {
        st.deform.advanced_tab = false;
        return false;
    }
    let mut selected = usize::from(st.deform.advanced_tab);
    let options = [
        (aurora_i18n::tr!("shape-deform-tab-standard"), true),
        (aurora_i18n::tr!("shape-deform-tab-advanced-beta"), true),
    ];
    if widgets::segmented(ui, p, &mut selected, &options) {
        if selected == 1 && st.deform.asks_first() {
            // the dialog says what it is, and that saving uploads (fees)
            st.deform.notice_hide = st.deform.store.hide_notice;
            st.deform.unlock_prompt = true;
        } else {
            st.deform.advanced_tab = selected == 1;
        }
    }
    ui.add_space(4.0);
    st.deform.advanced_tab
}

/// The Advanced On / Off beside the category's name, on both tabs once
/// Advanced Deformation is unlocked (`shown`): off shows the body without
/// it and saves the shape without it; its values are kept for as long as
/// the Studio is open (and in the record once saved), and come back with
/// it. Returns true when `on` changed.
pub fn switch(ui: &mut egui::Ui, p: &Palette, on: &mut bool, shown: bool, enabled: bool) -> bool {
    if !shown {
        return false;
    }
    ui.add_enabled_ui(enabled, |ui| {
        widgets::switch_labeled(ui, p, on, aurora_i18n::tr!("shape-deform-switch"))
    })
    .inner
    .on_hover_text(aurora_i18n::tr!("shape-deform-switch-hint"))
    .changed()
}

/// The Advanced sliders of `cat`. Returns true when a value changed.
pub fn list(ui: &mut egui::Ui, p: &Palette, st: &mut State, cat: Cat, modify: bool) -> bool {
    let before = st.deform.values.clone();
    let changed = list_inner(ui, p, st, cat, modify);
    // one undo step per drag or field edit (Ctrl+Z / Ctrl+Y in the Studio)
    if st.deform.values != before {
        st.deform.begin_edit(&before);
    }
    if !ui.input(|i| i.pointer.any_down()) && !st.editing {
        st.deform.end_edit();
    }
    changed
}

fn list_inner(ui: &mut egui::Ui, p: &Palette, st: &mut State, cat: Cat, modify: bool) -> bool {
    let mut changed = false;
    let busy = st.deform.saver.busy() || st.draft.as_ref().is_some_and(|d| d.pending.is_some());
    let enabled = modify && !busy;
    let sliders = catalog::of(cat);
    // the beta tag, symmetry and the info (On / Off is beside the
    // category's name)
    ui.horizontal(|ui| {
        tag(
            ui,
            p,
            aurora_i18n::tr!("shape-deform-beta"),
            Some(aurora_i18n::tr!("shape-deform-beta-tip")),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.scope(|ui| widgets::glyph(ui, "info-circle-filled", p.muted, 16.0))
                .response
                .on_hover_text(aurora_i18n::tr!("shape-deform-info-fitted"));
            let symmetric = st.deform.symmetry();
            if widgets::icon_toggle(ui, p, "flip-horizontal", aurora_i18n::tr!("shape-deform-symmetry"), symmetric) && enabled {
                st.deform.set_symmetry(!symmetric);
                changed = true;
            }
        });
    });
    // the resets: this category, every Advanced slider
    let ids: Vec<&str> = sliders.iter().map(|s| s.id).collect();
    let category_changed = ids.iter().any(|id| st.deform.values.get(id).is_some());
    ui.horizontal(|ui| {
        if widgets::action_button_if(
            ui,
            p,
            "restore",
            aurora_i18n::tr!("shape-deform-reset-category"),
            ActionKind::Flat,
            Vec2::new(0.0, 24.0),
            enabled && st.deform.enabled && category_changed,
        )
        .on_hover_text(aurora_i18n::tr!("shape-deform-reset-category-hint"))
        .clicked()
        {
            st.deform.values.reset(&ids);
            changed = true;
        }
        if widgets::action_button_if(
            ui,
            p,
            "restore",
            aurora_i18n::tr!("shape-deform-reset-all"),
            ActionKind::Flat,
            Vec2::new(0.0, 24.0),
            enabled && st.deform.enabled && !st.deform.values.is_neutral(),
        )
        .on_hover_text(aurora_i18n::tr!("shape-deform-reset-all-hint"))
        .clicked()
        {
            st.deform.values.clear();
            changed = true;
        }
    });
    if !st.deform.conflicts.is_empty() && st.deform.enabled {
        ui.label(RichText::new(aurora_i18n::tr!("shape-deform-conflict")).size(12.0).color(p.warn));
    }
    if let Some((text, error)) = &st.deform.status {
        ui.label(RichText::new(text).size(12.0).color(if *error { p.warn } else { p.muted }));
    }
    if !st.deform.enabled {
        ui.add_space(8.0);
        ui.label(RichText::new(aurora_i18n::tr!("shape-deform-off-message")).color(p.muted));
        return changed;
    }
    ui.add_space(4.0);
    let symmetric = st.deform.symmetry();
    egui::ScrollArea::vertical()
        .id_salt(("shape_deform_list", cat))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut section = None;
            for slider in sliders {
                if section != Some(slider.section) {
                    section = Some(slider.section);
                    let label = slider.section.label();
                    if !label.is_empty() {
                        ui.add_space(8.0);
                        ui.label(RichText::new(label.to_uppercase()).size(11.0).strong().color(p.muted_dim));
                    }
                }
                let sides: &[(usize, Option<&str>)] = if slider.sided && !symmetric {
                    &[(0, Some("L")), (1, Some("R"))]
                } else {
                    &[(0, None)]
                };
                for &(side, mark) in sides {
                    changed |= row(ui, p, st, slider, side, mark, enabled);
                }
            }
        });
    changed
}

/// One Advanced slider in the Studio's row look.
fn row(ui: &mut egui::Ui, p: &Palette, st: &mut State, slider: &catalog::Slider, side: usize, mark: Option<&str>, enabled: bool) -> bool {
    let value = st.deform.values.value(slider.id, side);
    let saved = st.deform.opened.value(slider.id, side);
    let width = ui.available_width();
    let mut new_value = None;
    // the worn body does not follow it: greyed out, still editable
    let ignored = st.deform.ignored.contains(&slider.id);
    ui.push_id((slider.id, side), |ui| {
        if ignored {
            ui.multiply_opacity(0.45);
        }
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                pictogram::show(ui, slider.region, 30.0, p.muted.gamma_multiply(0.5), p.violet_light);
                ui.vertical(|ui| {
                    ui.set_width(width - 30.0 - 60.0 - 24.0 - 3.0 * ui.spacing().item_spacing.x);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new((slider.label)()).strong().color(p.ink))
                            .on_hover_text((slider.tip)());
                        if value != saved {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 3.0, p.violet_light);
                        }
                        if let Some(mark) = mark {
                            tag(ui, p, mark, None);
                        }
                        if ignored {
                            tag(
                                ui,
                                p,
                                aurora_i18n::tr!("shape-deform-ignored-tag"),
                                Some(aurora_i18n::tr!("shape-deform-ignored-hint")),
                            );
                        } else if slider.fitted() {
                            tag(
                                ui,
                                p,
                                aurora_i18n::tr!("shape-deform-fitted-tag"),
                                Some(aurora_i18n::tr!("shape-deform-fitted-hint")),
                            );
                        }
                    });
                    if let Some(v) = track(ui, p, value, saved, enabled) {
                        new_value = Some(v);
                    }
                });
                ui.add_enabled_ui(enabled, |ui| {
                    let mut v = value;
                    let field = ui.add_sized(
                        Vec2::new(48.0, 26.0),
                        egui::DragValue::new(&mut v).range(-100.0..=100.0).speed(0.5).max_decimals(0),
                    );
                    if field.changed() && v != value {
                        new_value = Some(v);
                    }
                    st.editing |= field.dragged() || field.has_focus();
                    if widgets::icon_button(ui, p, "restore", aurora_i18n::tr!("shape-deform-reset-slider"), value != 0.0) {
                        new_value = Some(0.0);
                    }
                });
            });
            ui.add_space(6.0);
        });
    });
    if let Some(v) = new_value
        && v != value
    {
        let symmetric = st.deform.symmetry();
        st.deform.values.set(slider.id, side, v, symmetric);
        return true;
    }
    false
}

/// The Studio's track for −100..100: the fill from 0 to the value, the
/// centre mark, the saved value's mark while it differs, the knob. A press
/// or drag sets the value smoothly, a double click goes back to the saved
/// value, the wheel moves it by one.
fn track(ui: &mut egui::Ui, p: &Palette, value: f32, saved: f32, enabled: bool) -> Option<f32> {
    let size = Vec2::new(ui.available_width(), 20.0);
    let (rect, response) = ui.allocate_exact_size(size, if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let inner = (rect.width() - 14.0).max(1.0);
    let x = |v: f32| rect.left() + 7.0 + inner * (v + 100.0) / 200.0;
    let mut out = None;
    if enabled {
        if (response.dragged() || response.is_pointer_button_down_on())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let v = ((pos.x - rect.left() - 7.0) / inner * 200.0 - 100.0).clamp(-100.0, 100.0);
            out = Some((v * 10.0).round() / 10.0);
        }
        if response.double_clicked() {
            out = Some(saved);
        }
        if response.hovered() {
            let steps: f32 = ui.ctx().input_mut(|i| {
                let steps: f32 = i
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => Some(delta.y.signum()),
                        _ => None,
                    })
                    .sum();
                if steps != 0.0 {
                    i.smooth_scroll_delta = Vec2::ZERO;
                }
                steps
            });
            if steps != 0.0 {
                out = Some((value.round() + steps).clamp(-100.0, 100.0));
            }
        }
    }
    if !ui.is_rect_visible(rect) {
        return out;
    }
    let ctx = ui.ctx();
    let shown = ctx.animate_value_with_time(response.id, value, 0.06);
    let grow = ctx.animate_bool_with_time(response.id.with("grow"), enabled && (response.hovered() || response.dragged()), 0.1);
    let painter = ui.painter();
    let y = rect.center().y;
    let th = 3.0 + grow;
    let bar = Rect::from_min_max(
        Pos2::new(rect.left() + 7.0, y - th * 0.5),
        Pos2::new(rect.right() - 7.0, y + th * 0.5),
    );
    painter.rect_filled(bar, widgets::TRACK_RADIUS, p.ink.gamma_multiply(0.12 + 0.06 * grow));
    let (a, b) = (x(shown.min(0.0)), x(shown.max(0.0)));
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(a, bar.top()), Pos2::new(b, bar.bottom())),
        widgets::TRACK_RADIUS,
        if enabled { p.violet } else { p.muted_dim },
    );
    let tick = |at: f32, half: f32, color| {
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(at - 1.0, y - half), Pos2::new(at + 1.0, y + half)),
            0.0,
            color,
        );
    };
    tick(x(0.0), 4.5, p.muted.gamma_multiply(0.8));
    if value != saved {
        tick(x(saved), 6.5, p.warn.gamma_multiply(0.9));
    }
    let knob = Pos2::new(x(shown), y);
    if enabled && (value != saved || grow > 0.05) {
        painter.circle_filled(knob, 9.5 + 2.5 * grow, p.violet.gamma_multiply(0.22 + 0.2 * grow));
    }
    painter.circle_filled(knob, 6.5 + 1.5 * grow, if enabled { p.ink } else { p.muted });
    out
}

/// The unlock dialog and the fee dialog of a save.
pub fn dialogs(ctx: &egui::Context, p: &Palette, st: &mut State) {
    if st.deform.unlock_prompt {
        let mut enable = false;
        let mut cancel = false;
        let response = widgets::Modal::new(Id::unique("shape_deform_unlock")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                widgets::glyph(ui, "sparkles-filled", p.violet_light, 20.0);
                ui.label(
                    RichText::new(aurora_i18n::tr!("shape-deform-unlock-title-beta"))
                        .strong()
                        .size(17.0)
                        .color(p.ink),
                );
            });
            ui.add_space(6.0);
            ui.label(RichText::new(aurora_i18n::tr!("shape-deform-unlock-text")).color(p.ink));
            ui.add_space(8.0);
            widgets::checkbox(ui, p, &mut st.deform.notice_hide, aurora_i18n::tr!("shape-deform-notice-hide"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                cancel = widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked();
                enable =
                    widgets::primary_button_sized(ui, p, aurora_i18n::tr!("shape-deform-unlock-enable"), Vec2::new(220.0, 30.0)).clicked();
            });
        });
        // the click that opened the dialog is not a click outside it
        if response.should_close() && std::mem::replace(&mut st.deform.unlock_shown, true) {
            cancel = true;
        }
        if enable || cancel {
            st.deform.unlock_shown = false;
        }
        if enable {
            st.deform.unlock();
        } else if cancel {
            st.deform.unlock_prompt = false;
            st.deform.advanced_tab = false;
        }
    }
    if let Stage::Confirm { cost, .. } = st.deform.saver.stage {
        let mut answer = None;
        let response = widgets::Modal::new(Id::unique("shape_deform_fee")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("shape-deform-fee-title"))
                    .strong()
                    .size(17.0)
                    .color(p.ink),
            );
            ui.add_space(6.0);
            ui.label(RichText::new(aurora_i18n::tr!("shape-deform-fee-text")).color(p.ink));
            ui.add_space(4.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("shape-deform-fee-cost", cost = cost as i64))
                    .strong()
                    .color(p.ink),
            );
            ui.add_space(10.0);
            // the choices, the paid one first; the others pay nothing
            let width = ui.available_width();
            let upload = aurora_i18n::tr!("shape-deform-fee-upload", cost = cost as i64);
            if widgets::primary_button_sized(ui, p, &upload, Vec2::new(width, 30.0)).clicked() {
                answer = Some(FeeAnswer::Upload);
            }
            ui.add_space(4.0);
            if widgets::action_button(
                ui,
                p,
                "history",
                aurora_i18n::tr!("shape-deform-fee-draft"),
                ActionKind::Flat,
                Vec2::new(width, 30.0),
            )
            .on_hover_text(aurora_i18n::tr!("shape-deform-fee-draft-hint"))
            .clicked()
            {
                answer = Some(FeeAnswer::Draft);
            }
            ui.add_space(4.0);
            if widgets::action_button(
                ui,
                p,
                "device-floppy-filled",
                aurora_i18n::tr!("shape-deform-fee-without"),
                ActionKind::Flat,
                Vec2::new(width, 30.0),
            )
            .on_hover_text(aurora_i18n::tr!("shape-deform-fee-without-hint"))
            .clicked()
            {
                answer = Some(FeeAnswer::WithoutAdvanced);
            }
            ui.add_space(4.0);
            if widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                answer = Some(FeeAnswer::Cancel);
            }
        });
        if response.should_close() && answer.is_none() {
            answer = Some(FeeAnswer::Cancel);
        }
        if answer.is_some() {
            st.deform.answer = answer;
        }
    }
}
