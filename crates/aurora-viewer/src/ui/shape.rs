// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpaneleditwearable.cpp, newview/llpaneleditwearable.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/panel_edit_wearable.xml (the
//   `revert_btn` of the shape editor)
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project,
//     Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Firestorm's shape editor layout with Aurora's shared surfaces and controls.
use super::widgets::{self, ActionKind};
use crate::{
    shape_editor::{State, catalog},
    theme::Palette,
    world::World,
};
use egui::{RichText, Vec2};

pub enum Action {
    Save(Option<String>),
    Retry,
    Appearance(AppearanceAction),
}

#[derive(Debug, PartialEq)]
pub enum AppearanceAction {
    Camera(bool),
    Pose(bool),
}

#[derive(Clone, Copy)]
pub struct AppearanceControls {
    pub camera: bool,
    pub pose: bool,
}

impl From<&crate::settings::Settings> for AppearanceControls {
    fn from(settings: &crate::settings::Settings) -> Self {
        Self {
            camera: settings.appearance_camera_movement,
            pose: settings.customize_animation,
        }
    }
}

pub(super) fn appearance_controls(ui: &mut egui::Ui, p: &Palette, mut controls: AppearanceControls) -> Vec<AppearanceAction> {
    let mut actions = Vec::new();
    for (value, label, hint, camera) in [
        (
            &mut controls.camera,
            aurora_i18n::tr!("appearance-editor-camera"),
            aurora_i18n::tr!("ui-options-appearance-camera-hint"),
            true,
        ),
        (
            &mut controls.pose,
            aurora_i18n::tr!("shape-a-pose"),
            aurora_i18n::tr!("ui-options-customize-animation-hint"),
            false,
        ),
    ] {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::switch_labeled(ui, p, value, label).on_hover_text(hint).changed() {
                    actions.push(if camera {
                        AppearanceAction::Camera(*value)
                    } else {
                        AppearanceAction::Pose(*value)
                    });
                }
            });
        });
    }
    actions
}

/// The editor's title row: the item's name, then LLPanelEditWearable's
/// Import button (panel_edit_wearable.xml `import_btn`) and an Export button,
/// shared by the shape, physics and layer editors. Import reads an appearance
/// XML into the draft (`shape_editor::xml_import`); it is greyed out without
/// modify rights, as there. Export writes the draft to one
/// (`shape_editor::xml_export`), greyed out without modify rights too
/// (`actions::appearance_xml_export_allowed`). Which one was clicked.
pub(super) fn name_row(ui: &mut egui::Ui, p: &Palette, glyph: Option<&str>, name: RichText, import: bool, export: bool) -> (bool, bool) {
    let mut clicked = (false, false);
    let buttons = |ui: &mut egui::Ui, clicked: &mut (bool, bool)| {
        clicked.1 = widgets::action_button_if(
            ui,
            p,
            "file-export",
            aurora_i18n::tr!("appearance-xml-export-button"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
            export,
        )
        .on_hover_text(aurora_i18n::tr!("appearance-xml-export-hint"))
        .on_disabled_hover_text(aurora_i18n::tr!("appearance-xml-export-hint"))
        .clicked();
        clicked.0 = widgets::action_button_if(
            ui,
            p,
            "file-import",
            aurora_i18n::tr!("appearance-xml-import-button"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
            import,
        )
        .on_hover_text(aurora_i18n::tr!("appearance-xml-import-hint"))
        .on_disabled_hover_text(aurora_i18n::tr!("appearance-xml-import-hint"))
        .clicked();
    };
    // The buttons go under the name when both would not fit on one row
    // (the physics editor is narrow, item names are long), so the name is
    // not cut down to a few letters.
    let spacing = ui.spacing().item_spacing.x;
    let buttons_w: f32 = [
        ("file-export", aurora_i18n::tr!("appearance-xml-export-button")),
        ("file-import", aurora_i18n::tr!("appearance-xml-import-button")),
    ]
    .iter()
    .map(|(icon, label)| widgets::action_button_keyed_content(ui, icon, label, None) + widgets::KEYED_PAD + spacing)
    .sum();
    let glyph_w = if glyph.is_some() { 24.0 + spacing } else { 0.0 };
    let name_w = egui::WidgetText::from(name.clone())
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
        .size()
        .x;
    let one_row = glyph_w + name_w + spacing + buttons_w <= ui.available_width();
    ui.horizontal(|ui| {
        if let Some(icon) = glyph {
            widgets::glyph(ui, icon, p.muted, 24.0);
        }
        if one_row {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                buttons(ui, &mut clicked);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(name.clone()).truncate());
                });
            });
        } else {
            ui.add(egui::Label::new(name.clone()).truncate());
        }
    });
    if !one_row {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                buttons(ui, &mut clicked);
            });
        });
    }
    clicked
}

fn groups() -> [&'static str; 9] {
    [
        aurora_i18n::tr!("shape-group-body"),
        aurora_i18n::tr!("shape-group-head"),
        aurora_i18n::tr!("shape-group-eyes"),
        aurora_i18n::tr!("shape-group-ears"),
        aurora_i18n::tr!("shape-group-nose"),
        aurora_i18n::tr!("shape-group-mouth"),
        aurora_i18n::tr!("shape-group-chin"),
        aurora_i18n::tr!("shape-group-torso"),
        aurora_i18n::tr!("shape-group-legs"),
    ]
}

fn category_wheel(
    ctx: &egui::Context,
    group: usize,
    remainder: &mut f32,
    last_frame: &mut Option<u64>,
    response: &egui::Response,
    enabled: bool,
) -> Option<usize> {
    if !enabled || !response.contains_pointer() {
        *remainder = 0.0;
        return None;
    }
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    if *last_frame == Some(frame) {
        return None;
    }
    *last_frame = Some(frame);
    let delta = ctx.input_mut(|input| {
        let delta: f32 = input
            .events
            .iter()
            .filter_map(|event| {
                let egui::Event::MouseWheel {
                    unit, delta, modifiers, ..
                } = event
                else {
                    return None;
                };
                (*modifiers == egui::Modifiers::NONE).then_some(
                    (delta.x + delta.y)
                        / match unit {
                            egui::MouseWheelUnit::Point => 55.0,
                            _ => 1.0,
                        },
                )
            })
            .filter(|delta| delta.is_finite())
            .sum::<f32>()
            .clamp(-9.0, 9.0);
        if delta != 0.0 {
            input.smooth_scroll_delta = Vec2::ZERO;
        }
        delta
    });
    *remainder += delta;
    let steps = remainder.trunc() as i32;
    *remainder -= steps as f32;
    if steps != 0 {
        let next = (group as i32 - steps).clamp(0, 8) as usize;
        if next != group {
            ctx.request_repaint();
            return Some(next);
        }
    }
    None
}

pub fn show(ctx: &egui::Context, p: &Palette, world: &mut World, st: &mut State, controls: AppearanceControls) -> (Vec<Action>, Vec<i32>) {
    let closed_by_save = std::mem::take(&mut st.closed_by_save);
    if !st.open {
        if closed_by_save {
            widgets::closed_by_user(ctx, "shape_editor");
        }
        return (Vec::new(), Vec::new());
    }
    let mut actions = Vec::new();
    let had_confirmation = st.close_confirmation;
    let had_copy = st.copy_name.is_some();
    let mut visible = Vec::new();
    let mut changed = false;
    st.editing = false;
    let mut open = true;
    let mut close = false;
    let mut reset = false;
    let mut reverted = false;
    let mut import = false;
    let mut export = false;
    let modify = st.draft.as_ref().is_some_and(|draft| draft.can_modify(world));
    if let Some((message, imported)) = st.xml.poll(st.draft.as_mut(), modify, &world.avatar_lib.shape_params) {
        st.message = message;
        changed |= imported;
    }
    if let Some(message) = st.xml_export.poll() {
        st.message = message;
    }
    let mut floater = widgets::Floater::new(
        "shape_editor",
        aurora_i18n::tr!("shape-title"),
        egui::pos2(28.0, 64.0),
        Vec2::new(440.0, 680.0),
    )
    .help(aurora_i18n::tr!("shape-help"));
    floater.min_size = Vec2::new(350.0, 430.0);
    floater.show(ctx, p, &mut open, |ui| {
        if let Some(draft) = &mut st.draft {
            let busy = draft.pending.is_some();
            let modify = draft.can_modify(world);
            let copy = draft.can_copy(world);
            let male = draft.edited.params.get(&80).copied().unwrap_or(0.0) > 0.5;
            widgets::surface(ui, p, |ui| {
                ui.set_min_width(ui.available_width());
                (import, export) = name_row(
                    ui,
                    p,
                    Some("man-filled"),
                    RichText::new(&draft.item.name).strong().size(15.0).color(p.ink),
                    modify && !busy && !st.xml.busy(),
                    draft.can_export_xml(world) && !st.xml_export.busy(),
                );
                ui.columns(2, |columns| {
                    columns[0].add_enabled_ui(modify && !busy, |ui| {
                        let mut selection = male;
                        ui.horizontal(|ui| {
                            widgets::radio_value(ui, p, &mut selection, true, aurora_i18n::tr!("shape-male"));
                            widgets::radio_value(ui, p, &mut selection, false, aurora_i18n::tr!("shape-female"));
                        });
                        if selection != male {
                            draft.edited.params.insert(80, f32::from(selection));
                            changed = true;
                        }
                    });
                    let weights = world
                        .avatar_lib
                        .shape_params
                        .weights_with(world.server_visual_params(), &draft.edited.params);
                    let shape = world.avatar_lib.shape_params.shape_weights(&weights, &world.avatar_lib.rig);
                    let (_, height) = crate::scene::shape::body_size(&world.avatar_lib.rig, &shape.local_pos, &shape.scale);
                    // LLPanelEditWearable::updateTypeSpecificControls adds 0.195 m
                    // to the server collision height for the displayed stature.
                    let height = height + 0.195;
                    columns[0].horizontal(|ui| {
                        let value = aurora_i18n::number((height * if st.feet { 3.28084 } else { 1.0 }) as f64, 2);
                        ui.label(RichText::new(aurora_i18n::tr!("shape-height", value = value)).color(p.muted));
                        if widgets::flat_button(
                            ui,
                            p,
                            if st.feet {
                                aurora_i18n::tr!("shape-feet")
                            } else {
                                aurora_i18n::tr!("shape-meters")
                            },
                        )
                        .clicked()
                        {
                            st.feet = !st.feet;
                        }
                    });
                    actions.extend(
                        appearance_controls(&mut columns[1], p, controls)
                            .into_iter()
                            .map(Action::Appearance),
                    );
                });
            });
            ui.add_space(6.0);
            let names = groups();
            let category_row = ui.horizontal(|ui| {
                if widgets::icon_button(ui, p, "arrow-left", aurora_i18n::tr!("common-previous"), st.group > 0) {
                    st.group -= 1;
                    st.filter.clear();
                }
                let width = (ui.available_width() - 28.0).max(180.0);
                let count = (width / 72.0).floor().clamp(3.0, 9.0) as usize;
                let start = st.group.saturating_sub(count / 2).min(9 - count);
                let mut selected = st.group - start;
                let tabs: Vec<_> = names[start..start + count].iter().map(|name| (*name, true)).collect();
                ui.scope(|ui| {
                    ui.set_width(width);
                    if widgets::tabs(ui, p, &mut selected, &tabs) {
                        st.filter.clear();
                    }
                });
                st.group = start + selected;
                if widgets::icon_button(ui, p, "arrow-right", aurora_i18n::tr!("common-next"), st.group < 8) {
                    st.group += 1;
                    st.filter.clear();
                }
            });
            if let Some(group) = category_wheel(
                ctx,
                st.group,
                &mut st.category_wheel,
                &mut st.category_wheel_frame,
                &category_row.response,
                !had_confirmation && !had_copy,
            ) {
                st.group = group;
                st.filter.clear();
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 32.0 - ui.spacing().item_spacing.x).max(80.0);
                widgets::search_field(ui, p, &mut st.filter, aurora_i18n::tr!("shape-search"), width);
                if widgets::icon_toggle(ui, p, "photo-filled", aurora_i18n::tr!("shape-hints"), st.hints) {
                    st.hints = !st.hints;
                }
            });
            if !modify {
                ui.label(RichText::new(aurora_i18n::tr!("shape-readonly")).color(p.warn));
            }
            let sex = if draft.edited.params.get(&80).copied().unwrap_or(0.0) > 0.5 {
                2
            } else {
                1
            };
            let query = st.filter.trim().to_lowercase();
            let mut params: Vec<_> = catalog::PARAMS
                .iter()
                .filter(|param| {
                    param.sex & sex != 0
                        && (if query.is_empty() {
                            param.group == st.group
                        } else {
                            param.labels().0.to_lowercase().contains(&query)
                        })
                })
                .collect();
            params.sort_by(|a, b| a.group.cmp(&b.group).then(a.order.total_cmp(&b.order)).then(a.id.cmp(&b.id)));
            // LLPanelEditWearable keeps its save controls at the bottom.
            // Lay them out first using their actual height: an unreserved
            // pending/wrapped label otherwise grows the floater every frame.
            let rest = ui.available_rect_before_wrap();
            ui.allocate_rect(rest, egui::Sense::hover());
            let mut footer = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rest)
                    .layout(egui::Layout::bottom_up(egui::Align::Min)),
            );
            if busy {
                footer.label(RichText::new(aurora_i18n::tr!("shape-saving")).color(p.muted));
            }
            footer.add_enabled_ui(!busy, |ui| {
                // Four equal columns, each never narrower than the laid-out
                // button needs: a long label (French "Rétablir les valeurs",
                // ~134 points against a ~100-point column at the 440-point
                // window) would otherwise overlap its neighbour; the row wraps
                // onto another line when the four do not fit.
                fn footer_size(ui: &egui::Ui, column: f32, icon: &str, label: &str) -> Vec2 {
                    let content = widgets::action_button_keyed_content(ui, icon, label, None) + widgets::KEYED_PAD;
                    Vec2::new(column.max(content), 30.0)
                }
                // Reserve the whole wrapped height before placing the
                // row: this footer is bottom-up, so a second wrapped
                // line below the first would fall past the bottom of
                // `rest` and outside the floater (Save clipped at
                // narrow widths, e.g. with the French labels). `rows`
                // is the greedy wrap of the four content-sized
                // buttons at the available width.
                let column = ((ui.available_width() - 3.0 * ui.spacing().item_spacing.x) / 4.0).max(0.0);
                let save_as = aurora_i18n::tr!("common-save-as");
                let sizes = [
                    footer_size(ui, column, "copy-filled", save_as),
                    footer_size(ui, column, "history", aurora_i18n::tr!("shape-reset")),
                    footer_size(ui, column, "restore", aurora_i18n::tr!("common-cancel")),
                    footer_size(ui, column, "device-floppy", aurora_i18n::tr!("common-save")),
                ];
                let spacing = ui.spacing().item_spacing;
                let mut rows = 1usize;
                let mut used = sizes[0].x;
                for size in &sizes[1..] {
                    if used + spacing.x + size.x > ui.available_width() {
                        rows += 1;
                        used = size.x;
                    } else {
                        used += spacing.x + size.x;
                    }
                }
                let height = rows as f32 * 30.0 + (rows - 1) as f32 * spacing.y;
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if widgets::action_button_if(ui, p, "copy-filled", save_as, ActionKind::Flat, sizes[0], copy).clicked() {
                                st.copy_name = Some(draft.item.name.clone());
                            }
                            // LLPanelEditWearable's revert button (panel_edit_wearable.xml
                            // `revert_btn`): every value goes back to the saved wearable,
                            // the draft stays open. Only offered while there is something
                            // to revert.
                            let revert = aurora_i18n::tr!("shape-reset");
                            if widgets::action_button_if(ui, p, "history", revert, ActionKind::Flat, sizes[1], modify && draft.dirty())
                                .clicked()
                            {
                                reverted = true;
                            }
                            let cancel = aurora_i18n::tr!("common-cancel");
                            if widgets::action_button_if(ui, p, "restore", cancel, ActionKind::Flat, sizes[2], true).clicked() {
                                reset = true;
                                close = true;
                            }
                            let save = aurora_i18n::tr!("common-save");
                            if widgets::action_button_if(
                                ui,
                                p,
                                "device-floppy",
                                save,
                                ActionKind::Primary,
                                sizes[3],
                                modify && draft.dirty(),
                            )
                            .clicked()
                            {
                                actions.push(Action::Save(None));
                            }
                        });
                    },
                );
            });
            if !st.message.is_empty() {
                footer.add_space(6.0);
                footer.label(RichText::new(&st.message).size(12.0).color(p.warn));
            }
            footer.add_space(6.0);
            let mut controls = footer.new_child(
                egui::UiBuilder::new()
                    .max_rect(footer.available_rect_before_wrap())
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let ui = &mut controls;
            let available = ui.available_height().max(0.0);
            // Keep a complete row (both hints, captions and value) reachable
            // at the minimum viewport. Fixed row geometry makes virtualisation
            // accurate even while asynchronous previews replace placeholders.
            let image_size = ((widgets::scrolled_width(ui) - 8.0) * 0.5)
                .min(128.0)
                .min((available - 80.0).clamp(64.0, 128.0));
            let row_height = if st.hints { image_size + 80.0 } else { 67.0 };
            let mut hint_views: Vec<_> = Vec::new();
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("shape_parameters", st.group, st.hints))
                .max_height(available)
                .auto_shrink([false, false])
                .show_rows(ui, row_height, params.len(), |ui, range| {
                    if params.is_empty() {
                        ui.label(RichText::new(aurora_i18n::tr!("shape-no-results")).color(p.muted));
                    }
                    ui.add_enabled_ui(modify && !busy, |ui| {
                        for index in range {
                            let param = params[index];
                            let (label, min_label, max_label) = param.labels();
                            visible.push(param.id);
                            ui.push_id(param.id, |parent| {
                                let (rect, _) =
                                    parent.allocate_exact_size(Vec2::new(parent.available_width(), row_height), egui::Sense::hover());
                                let mut row = parent.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(egui::Layout::top_down(egui::Align::Min)),
                                );
                                row.set_clip_rect(rect.intersect(parent.clip_rect()));
                                row.spacing_mut().item_spacing.y = 3.0;
                                let ui = &mut row;
                                ui.label(RichText::new(label).strong().color(p.ink));
                                if st.hints {
                                    ui.horizontal(|ui| {
                                        for (max, text) in [(false, min_label), (true, max_label)] {
                                            ui.vertical(|ui| {
                                                let size = Vec2::splat(image_size);
                                                let response = if let Some(model) = st.models.get(&(param.id, max)) {
                                                    let view = aurora_render::preview::View {
                                                        yaw: param.angle.to_radians(),
                                                        pitch: 0.0,
                                                        distance: param.distance * if param.group == 0 { 1.6 } else { 1.32 },
                                                        background: p.field.to_normalized_gamma_f32(),
                                                        ambient: [0.42; 3],
                                                        ..Default::default()
                                                    };
                                                    aurora_render::preview::paint_hint(
                                                        ui,
                                                        ui.scope_id().with(max),
                                                        model.clone(),
                                                        view,
                                                        size,
                                                    )
                                                } else {
                                                    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                                                    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
                                                    ui.painter().text(
                                                        rect.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        aurora_i18n::tr!("shape-preview-loading"),
                                                        egui::FontId::proportional(11.0),
                                                        p.muted,
                                                    );
                                                    response
                                                };
                                                ui.painter().rect_stroke(
                                                    response.rect,
                                                    ui.visuals().window_corner_radius,
                                                    egui::Stroke::new(1.0, if response.hovered() { p.violet_light } else { p.raised }),
                                                    egui::StrokeKind::Inside,
                                                );
                                                if response.clicked() {
                                                    let step = (param.max - param.min) * 0.01;
                                                    let value = draft.value(param) + if max { step } else { -step };
                                                    draft.set(param, value);
                                                    changed = true;
                                                }
                                                ui.add(egui::Label::new(RichText::new(text).size(11.0).color(p.muted)).truncate());
                                            });
                                        }
                                    });
                                }
                                let old = draft.value(param);
                                let mut percent = (old - param.min) / (param.max - param.min) * 100.0;
                                let param_changed = draft.param_changed(param);
                                ui.horizontal(|ui| {
                                    // 62.0 for the DragValue and 20.0 for the
                                    // revert slot beside it, changed value or
                                    // not, so reverting never shifts the row.
                                    let trailing = 62.0 + 20.0 + 2.0 * ui.spacing().item_spacing.x;
                                    ui.spacing_mut().slider_width = (ui.available_width() - trailing).max(100.0);
                                    let a = ui.add(egui::Slider::new(&mut percent, 0.0..=100.0).show_value(false));
                                    let b = ui.add_sized(
                                        Vec2::new(62.0, 22.0),
                                        egui::DragValue::new(&mut percent)
                                            .range(0.0..=100.0)
                                            .speed(0.1)
                                            .custom_formatter(|value, _| aurora_i18n::number(value, 1))
                                            .custom_parser(aurora_i18n::parse_number),
                                    );
                                    if a.changed() || b.changed() {
                                        draft.set(param, param.min + (param.max - param.min) * percent / 100.0);
                                        changed = true;
                                    }
                                    st.editing |= a.dragged() || b.dragged() || b.has_focus();
                                    // Revert this value alone (Aurora's
                                    // addition: Firestorm reverts every value
                                    // at once, LLPanelEditWearable::revertChanges).
                                    if param_changed {
                                        if widgets::icon_button(ui, p, "history", aurora_i18n::tr!("shape-param-reset"), true) {
                                            draft.revert_param(param);
                                            changed = true;
                                        }
                                    } else {
                                        ui.add_space(20.0);
                                    }
                                });
                                ui.add_space(9.0);
                            });
                        }
                    });
                });
            // Keep offscreen geometry bounded to the visible rows.
            hint_views.extend(visible.iter().copied());
            st.models.retain(|(id, _), _| hint_views.contains(id));
        } else {
            ui.label(
                RichText::new(if st.loading.is_some() {
                    aurora_i18n::tr!("shape-loading")
                } else {
                    &st.message
                })
                .color(p.muted),
            );
            if st.loading.is_none()
                && widgets::action_button(
                    ui,
                    p,
                    "refresh",
                    aurora_i18n::tr!("shape-retry"),
                    ActionKind::Flat,
                    Vec2::new(120.0, 30.0),
                )
                .clicked()
            {
                actions.push(Action::Retry);
            }
        }
    });
    if reset && let Some(draft) = &mut st.draft {
        draft.edited = draft.original.clone();
    }
    if reverted && let Some(draft) = &mut st.draft {
        draft.revert();
    }
    if import && let Some(draft) = &st.draft {
        st.message.clear();
        st.xml.start(ctx, draft);
    }
    if export && let Some(draft) = &st.draft {
        st.message.clear();
        let allowed = draft.can_export_xml(world);
        if let Err(message) = st.xml_export.start(ctx, draft, allowed, &world.avatar_lib.shape_params) {
            st.message = message;
        }
    }
    if changed || reset || reverted {
        st.changed(world);
    }
    if !open || (!had_confirmation && !had_copy && ctx.input(|i| i.key_pressed(egui::Key::Escape))) || close {
        if st.draft.as_ref().is_some_and(|d| d.pending.is_some()) {
            st.open = true;
        } else if st.draft.as_ref().is_some_and(|d| d.dirty()) {
            st.close_confirmation = true;
        } else {
            st.close(world);
            widgets::closed_by_user(ctx, "shape_editor");
        }
    }
    if st.copy_name.is_some() {
        let mut confirmed = false;
        let mut cancel = false;
        let response = widgets::Modal::new(egui::Id::unique("shape_copy_name")).show(ctx, |ui| {
            ui.set_width(350.0);
            ui.label(RichText::new(aurora_i18n::tr!("shape-save-as")).strong().size(17.0));
            if let Some(name) = &mut st.copy_name {
                ui.add(
                    egui::TextEdit::singleline(name)
                        .hint_text(aurora_i18n::tr!("shape-copy-name"))
                        .desired_width(f32::INFINITY),
                );
            }
            ui.horizontal(|ui| {
                if widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                    cancel = true;
                }
                if ui
                    .add_enabled_ui(st.copy_name.as_ref().is_some_and(|n| !n.trim().is_empty()), |ui| {
                        widgets::primary_button_sized(ui, p, aurora_i18n::tr!("common-save"), Vec2::new(140.0, 30.0))
                    })
                    .inner
                    .clicked()
                {
                    confirmed = true;
                }
            });
        });
        if had_copy && response.should_close() {
            cancel = true;
        }
        if confirmed {
            actions.push(Action::Save(st.copy_name.clone()));
        }
        if cancel {
            st.copy_name = None;
        }
    }
    if st.close_confirmation {
        let mut discard = false;
        let mut cancel = false;
        let mut save = false;
        let response = widgets::Modal::new(egui::Id::unique("shape_unsaved")).show(ctx, |ui| {
            ui.set_width(350.0);
            ui.label(RichText::new(aurora_i18n::tr!("shape-close-title")).strong().size(17.0));
            crate::ui::widgets::dialog_text(ui, aurora_i18n::tr!("shape-close-message"));
            ui.horizontal(|ui| {
                discard = widgets::flat_button(ui, p, aurora_i18n::tr!("shape-discard")).clicked();
                cancel = widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked();
                save = widgets::primary_button_sized(ui, p, aurora_i18n::tr!("common-save"), Vec2::new(120.0, 30.0)).clicked();
            });
        });
        if had_confirmation && response.should_close() {
            cancel = true;
        }
        if discard {
            st.close(world);
            widgets::closed_by_user(ctx, "shape_editor");
        }
        if cancel {
            st.close_confirmation = false;
        }
        if save {
            st.close_confirmation = false;
            st.close_after_save = true;
            actions.push(Action::Save(None));
        }
    }
    (actions, visible)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_and_layer_editors_offer_camera_above_pose_without_editing_the_draft() {
        for layer in [false, true] {
            let (mut world, mut shape) = crate::shape_editor::tests::fixture();
            let (mut layer_world, mut wearable, _) = crate::wearable_editor::tests::fixture(14);
            let ctx = egui::Context::default();
            let palette = crate::theme::Theme::default().palette();
            let mut draw = |events, controls| {
                let mut actions = Vec::new();
                let output = run_headless(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        if layer {
                            for action in super::super::wearable::show(
                                ui.ctx(),
                                &palette,
                                &mut layer_world,
                                &mut wearable,
                                &Default::default(),
                                controls,
                            ) {
                                if let super::super::wearable::Action::Appearance(action) = action {
                                    actions.push(action);
                                }
                            }
                        } else {
                            for action in show(ui.ctx(), &palette, &mut world, &mut shape, controls).0 {
                                if let Action::Appearance(action) = action {
                                    actions.push(action);
                                }
                            }
                        }
                    },
                );
                (actions, output)
            };
            let controls = AppearanceControls { camera: true, pose: true };
            let mut output = Default::default();
            for _ in 0..4 {
                let result = draw(Vec::new(), controls);
                assert!(result.0.is_empty());
                output = result.1;
            }
            let label = |key| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == aurora_i18n::text(key) => {
                            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                            assert!(shape.clip_rect.contains_rect(rect), "control stays visible");
                            Some(rect.center())
                        }
                        _ => None,
                    })
                    .expect("appearance control")
            };
            let camera = label("appearance-editor-camera");
            let pose = label("shape-a-pose");
            assert!(camera.y < pose.y);
            for (pos, expected) in [(camera, AppearanceAction::Camera(false)), (pose, AppearanceAction::Pose(false))] {
                for pressed in [true, false] {
                    let events = vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ];
                    let (actions, _) = draw(events, controls);
                    if pressed {
                        assert!(actions.is_empty());
                    } else {
                        assert_eq!(actions, vec![expected]);
                        break;
                    }
                }
            }
            assert!(!shape.draft.as_ref().expect("shape draft").dirty());
            assert!(!wearable.draft.as_ref().expect("layer draft").dirty());
        }
    }
    fn run_headless(ctx: &egui::Context, input: egui::RawInput, draw: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
        let mut output = ctx.run_ui(input, draw);
        // These tests inspect layout/input without a renderer. Explicitly
        // discard font/icon uploads as required by egui's debug assertions.
        output.textures_delta.clear();
        output
    }

    fn draw(ctx: &egui::Context, world: &mut World, state: &mut State, events: Vec<egui::Event>) -> Vec<Action> {
        let mut actions = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 800.0))),
            events,
            ..Default::default()
        };
        let _ = run_headless(ctx, input, |ui| {
            actions = show(
                ui.ctx(),
                &crate::theme::Theme::default().palette(),
                world,
                state,
                AppearanceControls { camera: true, pose: true },
            )
            .0;
        });
        actions
    }
    fn escape() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }
    #[test]
    fn wheel_over_categories_navigates_both_ways_and_respects_bounds_and_modals() {
        let (mut world, mut state) = crate::shape_editor::tests::fixture();
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 800.0))),
            ..Default::default()
        };
        let mut output = Default::default();
        for _ in 0..3 {
            output = run_headless(&ctx, input.clone(), |ui| {
                let _ = show(
                    ui.ctx(),
                    &crate::theme::Theme::default().palette(),
                    &mut world,
                    &mut state,
                    AppearanceControls { camera: true, pose: true },
                );
            });
        }
        let at = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == groups()[1] => Some(text.pos + text.galley.size() * 0.5),
                _ => None,
            })
            .expect("head category");
        let wheel = |unit, value| egui::Event::MouseWheel {
            unit,
            delta: Vec2::new(0.0, value),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            &ctx,
            &mut world,
            &mut state,
            vec![egui::Event::PointerMoved(at), wheel(egui::MouseWheelUnit::Line, -1.0)],
        );
        assert_eq!(state.group, 1);
        draw(&ctx, &mut world, &mut state, vec![wheel(egui::MouseWheelUnit::Line, 1.0)]);
        assert_eq!(state.group, 0);
        draw(&ctx, &mut world, &mut state, vec![wheel(egui::MouseWheelUnit::Point, -30.0)]);
        assert_eq!(state.group, 0);
        draw(&ctx, &mut world, &mut state, vec![wheel(egui::MouseWheelUnit::Point, -30.0)]);
        assert_eq!(state.group, 1);
        state.group = 8;
        draw(&ctx, &mut world, &mut state, vec![wheel(egui::MouseWheelUnit::Line, -1.0)]);
        assert_eq!(state.group, 8);
        draw(
            &ctx,
            &mut world,
            &mut state,
            vec![
                egui::Event::PointerMoved(egui::pos2(700.0, 650.0)),
                wheel(egui::MouseWheelUnit::Line, 1.0),
            ],
        );
        assert_eq!(state.group, 8);
        state.copy_name = Some("Copy".into());
        draw(
            &ctx,
            &mut world,
            &mut state,
            vec![egui::Event::PointerMoved(at), wheel(egui::MouseWheelUnit::Line, 1.0)],
        );
        assert_eq!(state.group, 8);
    }

    #[test]
    fn saving_and_wrapped_feedback_keep_the_editor_size_and_footer_visible() {
        for (screen, hints) in [
            (Vec2::new(1280.0, 1000.0), true),
            (Vec2::new(800.0, 560.0), true),
            (Vec2::new(800.0, 560.0), false),
        ] {
            let (mut world, mut state) = crate::shape_editor::tests::fixture();
            state.hints = hints;
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
                ..Default::default()
            };
            let mut frame = |state: &mut State| {
                run_headless(&ctx, input.clone(), |ui| {
                    let _ = show(
                        ui.ctx(),
                        &crate::theme::Theme::default().palette(),
                        &mut world,
                        state,
                        AppearanceControls { camera: true, pose: true },
                    );
                })
            };
            for _ in 0..8 {
                frame(&mut state);
            }
            let initial = egui::AreaState::load(&ctx, egui::Id::unique("shape_editor"))
                .and_then(|s| s.size)
                .expect("editor size");
            // Both save commands share the asynchronous pending state. Keep
            // each pending for many frames, as a real grid upload may be.
            for copy in [false, true] {
                state.draft.as_mut().expect("draft").pending = Some(uuid::Uuid::from_u128(91));
                state.copy_name = copy.then(|| "Copy".into());
                state.message.clear();
                for _ in 0..40 {
                    frame(&mut state);
                    let size = egui::AreaState::load(&ctx, egui::Id::unique("shape_editor"))
                        .and_then(|s| s.size)
                        .expect("editor size");
                    assert!((size - initial).length() < 0.5, "pending copy={copy}: {initial:?} -> {size:?}");
                }
                state.draft.as_mut().expect("draft").pending = None;
                state.copy_name = None;
            }
            for message in [
                aurora_i18n::tr!("shape-saved").to_owned(),
                aurora_i18n::tr!("shape-save-interrupted").repeat(3),
                String::new(),
            ] {
                state.message = message;
                for _ in 0..8 {
                    let output = frame(&mut state);
                    let size = egui::AreaState::load(&ctx, egui::Id::unique("shape_editor"))
                        .and_then(|s| s.size)
                        .expect("editor size");
                    assert!((size - initial).length() < 0.5, "feedback: {initial:?} -> {size:?}");
                    assert!(
                        output.shapes.iter().any(|shape| {
                            matches!(&shape.shape, egui::Shape::Text(text)
                            if text.galley.text() == aurora_i18n::tr!("common-save-as")
                            && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())))
                        }),
                        "footer must remain visible"
                    );
                }
            }
        }
    }

    #[test]
    fn drawing_the_editor_does_not_round_or_edit_the_original_shape() {
        let (mut world, mut state) = crate::shape_editor::tests::fixture();
        let ctx = egui::Context::default();
        let original = state.draft.as_ref().expect("draft").edited.params.clone();
        for _ in 0..8 {
            assert!(draw(&ctx, &mut world, &mut state, Vec::new()).is_empty());
        }
        assert_eq!(state.draft.as_ref().expect("draft").edited.params, original);
        assert!(!state.draft.as_ref().expect("draft").dirty());
    }

    #[test]
    fn compact_viewport_keeps_the_first_numeric_value_visible_with_hints() {
        let (mut world, mut state) = crate::shape_editor::tests::fixture();
        state.group = 1;
        let param = catalog::PARAMS
            .iter()
            .filter(|p| p.group == 1 && p.sex & 1 != 0)
            .min_by(|a, b| a.order.total_cmp(&b.order))
            .expect("first head control");
        let weight = state.draft.as_ref().expect("draft").value(param);
        let label = aurora_i18n::number(((weight - param.min) / (param.max - param.min) * 100.0) as f64, 1);
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 560.0))),
            ..Default::default()
        };
        let mut output = Default::default();
        for _ in 0..4 {
            output = run_headless(&ctx, input.clone(), |ui| {
                let _ = show(
                    ui.ctx(),
                    &crate::theme::Theme::default().palette(),
                    &mut world,
                    &mut state,
                    AppearanceControls { camera: true, pose: true },
                );
            });
        }
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape,egui::Shape::Text(text) if text.galley.text()==label
            && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos,text.galley.size())))),
            "first value must be visible above the footer"
        );
    }
    #[test]
    fn escape_on_a_dirty_shape_opens_confirmation_and_escape_again_keeps_the_draft() {
        let (mut world, mut state) = crate::shape_editor::tests::fixture();
        let ctx = egui::Context::default();
        state.draft.as_mut().expect("draft").edited.params.insert(33, 2.0);
        state.changed(&mut world);
        draw(&ctx, &mut world, &mut state, Vec::new());
        draw(&ctx, &mut world, &mut state, vec![escape()]);
        assert!(state.close_confirmation && state.open);
        draw(&ctx, &mut world, &mut state, Vec::new());
        draw(&ctx, &mut world, &mut state, vec![escape()]);
        assert!(!state.close_confirmation && state.open);
        assert!(state.draft.as_ref().expect("draft").dirty());
    }
    #[test]
    fn escape_cancels_save_as_without_closing_the_editor() {
        let (mut world, mut state) = crate::shape_editor::tests::fixture();
        let ctx = egui::Context::default();
        state.copy_name = Some("Copy".into());
        draw(&ctx, &mut world, &mut state, Vec::new());
        draw(&ctx, &mut world, &mut state, vec![escape()]);
        assert!(state.open && state.copy_name.is_none());
    }

    /// Escape closes the window as its cross does: it opens inside the next
    /// time. With unsaved changes it closes once they are discarded or
    /// saved, and stays where it is until then.
    #[test]
    fn the_shape_editor_closed_by_escape_opens_inside_the_next_time() {
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let ctx = frames.ctx.clone();
        let window = egui::Id::unique("shape_editor");
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for unsaved in ["", "discarded", "saved"] {
            let (mut world, mut state) = crate::shape_editor::tests::fixture();
            crate::outside::want(&ctx, window, true);
            crate::outside::set_native(&ctx, window, true);
            let draw = |frames: &mut Frames, world: &mut World, state: &mut State, events| {
                frames.run(events, |ui| {
                    let _ = show(ui.ctx(), &p, world, state, AppearanceControls { camera: true, pose: true });
                })
            };
            draw(&mut frames, &mut world, &mut state, Vec::new());
            if !unsaved.is_empty() {
                state.draft.as_mut().expect("draft").edited.params.insert(33, 2.0);
                state.changed(&mut world);
            }
            draw(&mut frames, &mut world, &mut state, vec![escape.clone()]);
            assert_eq!(state.open, !unsaved.is_empty());
            assert_eq!(crate::outside::wanted(&ctx, window), state.open, "{unsaved}: asked first");
            if unsaved == "discarded" {
                let mut texts = Vec::new();
                for _ in 0..3 {
                    texts = draw(&mut frames, &mut world, &mut state, Vec::new());
                }
                let discard = painted(&texts, aurora_i18n::tr!("shape-discard")).rect.center();
                frames.click(discard, |ui| {
                    let _ = show(
                        ui.ctx(),
                        &p,
                        &mut world,
                        &mut state,
                        AppearanceControls { camera: true, pose: true },
                    );
                });
            } else if unsaved == "saved" {
                // as its Save does
                state.close_confirmation = false;
                state.close_after_save = true;
                let Some(aurora_net::NetCommand::SaveWearable { request, item, .. }) = state.save(&world, None) else {
                    panic!("a save")
                };
                draw(&mut frames, &mut world, &mut state, Vec::new());
                assert!(state.open && crate::outside::wanted(&ctx, window), "not saved yet");
                state.saved(&mut world, request, Ok(*item));
                draw(&mut frames, &mut world, &mut state, Vec::new());
            }
            assert!(!state.open, "{unsaved}");
            assert!(!crate::outside::wanted(&ctx, window), "{unsaved}");
        }
    }

    /// The footer's "Revert" button (Firestorm's revert button, see
    /// `Draft::revert`) puts every value back and refreshes the preview, and
    /// does nothing while the draft is clean.
    #[test]
    fn the_revert_button_restores_every_value_and_refreshes_the_preview() {
        let (mut world, mut state) = crate::shape_editor::tests::fixture();
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        fn frame(ctx: &egui::Context, world: &mut World, state: &mut State, events: Vec<egui::Event>) -> egui::FullOutput {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            };
            run_headless(ctx, input, |ui| {
                let _ = show(
                    ui.ctx(),
                    &crate::theme::Theme::default().palette(),
                    world,
                    state,
                    AppearanceControls { camera: true, pose: true },
                );
            })
        }
        // Clean draft: the button is there but greyed out, a click changes nothing.
        for _ in 0..3 {
            frame(&ctx, &mut world, &mut state, Vec::new());
        }
        // Dirty it: one value moved, the preview follows.
        let height = catalog::PARAMS.iter().find(|p| p.id == 33).expect("height");
        {
            let draft = state.draft.as_mut().expect("draft");
            draft.set(height, 2.0);
        }
        state.changed(&mut world);
        let dirty_preview = world.visual_params(&world.agent_id).expect("preview").to_vec();
        let output = frame(&ctx, &mut world, &mut state, Vec::new());
        let at = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("shape-reset") => {
                    let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                    assert!(shape.clip_rect.contains_rect(rect), "revert button visible");
                    Some(rect.center())
                }
                _ => None,
            })
            .expect("revert button");
        let press = |pressed| {
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        };
        frame(&ctx, &mut world, &mut state, press(true));
        let output = frame(&ctx, &mut world, &mut state, press(false));
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("shape-reset")))
        );
        let draft = state.draft.as_ref().expect("draft");
        // The preview follows the revert, not just the draft values: it must
        // show the saved wearable again, exactly as `State::changed` builds
        // it from the draft (the mutation this click runs).
        let saved_preview = world
            .avatar_lib
            .shape_params
            .edit_values(world.server_visual_params(), &draft.original.params);
        let preview = world.visual_params(&world.agent_id).expect("preview").to_vec();
        assert_ne!(preview, dirty_preview, "preview left the edited value");
        assert_eq!(preview, saved_preview, "preview refreshed to the saved shape");
        assert!(!draft.dirty(), "every value is back");
        assert_eq!(
            draft.value(height),
            draft.original.params.get(&33).copied().unwrap_or(height.default)
        );
    }

    /// At a narrow width the four footer buttons wrap onto two lines
    /// (the French labels do it at the floater's 440-point default
    /// width; 400 points wraps in English too, 350 is the floater
    /// minimum). The bottom-up footer must reserve both lines:
    /// every button, Save included, stays inside the floater at
    /// each width. The merge queue's French pass exercises the
    /// 440-point case with the long French labels.
    #[test]
    fn a_wrapped_footer_keeps_every_button_inside_the_floater() {
        for width in [440.0, 400.0, 350.0] {
            let (mut world, mut state) = crate::shape_editor::tests::fixture();
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            state.draft.as_mut().expect("draft").edited.params.insert(33, 2.0);
            state.changed(&mut world);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 800.0))),
                ..Default::default()
            };
            let mut output = Default::default();
            for _ in 0..4 {
                output = run_headless(&ctx, input.clone(), |ui| {
                    let _ = show(
                        ui.ctx(),
                        &crate::theme::Theme::default().palette(),
                        &mut world,
                        &mut state,
                        AppearanceControls { camera: true, pose: true },
                    );
                });
            }
            for key in ["common-save-as", "shape-reset", "common-cancel", "common-save"] {
                let label = aurora_i18n::text(key);
                assert!(
                    output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text)
                        if text.galley.text() == label
                            && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())))),
                    "{label} must stay inside the floater at {width} points"
                );
            }
        }
    }
}
