// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatermodelpreview.cpp, newview/llfloatermodelpreview.h,
//   newview/llmeshrepository.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llfloaterimagepreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/floater_image_preview.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora import windows: stable layout, short labels, scoped advanced
//! controls and a persistent footer showing the exact confirmed price.

use super::*;
use crate::{
    theme::Palette,
    ui::widgets::{self, ActionKind, Floater, action_button, action_button_if, checkbox, flat_button},
};
use egui::{RichText, Vec2};

const IMPORT_POSITION: egui::Pos2 = egui::Pos2 { x: 48.0, y: 80.0 };

pub(super) mod destination;
mod folder_panel;
mod folder_preview;
mod footer;
mod inspector;
pub(crate) mod launcher;
pub(crate) mod local_status;
mod queue;
mod source_root;

pub(crate) const WINDOW: &str = "asset_imports_v7";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Batch,
    Folder,
    Permissions,
}
mod material_panel;
mod mesh_panel;
pub(crate) mod permission_panel;
mod sound_panel;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unified_tests;
mod zoom;

// egui's menu style and button strokes can change the padding between states.
// Keep popup row geometry fixed while still using native keyboard interaction.
fn selection<T: PartialEq>(ui: &mut egui::Ui, current: &mut T, value: T, label: impl Into<egui::WidgetText>) -> egui::Response {
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(8.0, 4.0);
            let w = &mut ui.visuals_mut().widgets;
            for visuals in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                visuals.bg_stroke = egui::Stroke::NONE;
                visuals.expansion = 0.0;
            }
            ui.add_sized(
                Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
                egui::Button::new(label.into())
                    .selected(*current == value)
                    .frame(true)
                    .frame_when_inactive(true)
                    .truncate(),
            )
        })
        .inner;
    if response.clicked() && *current != value {
        *current = value;
        let mut response = response;
        response.mark_changed();
        response
    } else {
        response
    }
}

/// Collapsible section under its title: the shared header, with the id a
/// stock `ui.collapsing` gave to the same title.
fn fold(ui: &mut egui::Ui, p: &Palette, title: &str, default_open: bool, body: impl FnOnce(&mut egui::Ui)) {
    widgets::collapsing(ui, p, title, title, default_open, body);
}

/// A flat text button of the toolbar, greyed out when `enabled` is false.
fn tool_button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> egui::Response {
    action_button_if(
        ui,
        p,
        "",
        label,
        ActionKind::Flat,
        Vec2::new(0.0, ui.spacing().interact_size.y),
        enabled,
    )
}

/// Swatch and picker of a glTF factor: linear components with a straight
/// alpha, edited as the sRGB bytes of the shared color picker. The factor is
/// written only when the user changes it, so an untouched one keeps its
/// exact value.
pub(crate) fn factor_swatch(ui: &mut egui::Ui, p: &Palette, id_salt: impl egui::AsIdSalt, factor: &mut [f32], alpha: bool) {
    use egui::ecolor::{gamma_u8_from_linear_f32, linear_f32_from_gamma_u8, linear_u8_from_linear_f32};
    let mut srgba = [255u8; 4];
    for (byte, linear) in srgba.iter_mut().zip(factor.iter()).take(3) {
        *byte = gamma_u8_from_linear_f32(*linear);
    }
    if let Some(a) = factor.get(3) {
        srgba[3] = linear_u8_from_linear_f32(*a);
    }
    if widgets::color_button(ui, p, id_salt, &mut srgba, alpha).changed() {
        for (linear, byte) in factor.iter_mut().zip(srgba).take(3) {
            *linear = linear_f32_from_gamma_u8(byte);
        }
        if let Some(a) = factor.get_mut(3) {
            *a = f32::from(srgba[3]) / 255.0;
        }
    }
}

pub enum Action {
    Files,
    Choose(Choice),
    Folder,
    Start,
    StartFor(Choice),
    #[cfg(feature = "motion-capture")]
    StartWebcam(Vec<Uuid>, i32),
    #[cfg(feature = "motion-capture")]
    CancelWebcam,
    Cancel,
    Preview(Uuid),
    Play(Uuid, bool),
    SeekSound(Uuid, f32),
    AnimationModel(Uuid),
    SelectAnimationModel(Uuid, Uuid),
    RemoveAnimationModel(Uuid),
    DefaultAnimationModel(Uuid),
    SoundGain(Uuid),
    Reload(Uuid),
    RestoreDraft(Uuid),
    ResetMesh(Uuid),
    Quote(Uuid),
    MeshFile(Uuid, usize),
    PhysicsPreset(Uuid, bool),
    Open(Uuid),
    Local(Uuid),
    ClearLocal(Uuid),
    RezLocal(Uuid),
    StageLocalUploads,
    MapFile(Uuid, usize),
    MapInventory(Uuid, usize),
    MapDrop(Uuid, usize, crate::ui::resource_drop::Target),
    Zoom(Uuid, Option<usize>),
    LargeMap(Uuid, usize),
    Remove(Uuid),
    Resume,
    ResumeFor(Choice),
    /// The answer to a quick import's question (`quick`).
    Quick(super::quick::Answer),
}

fn server_message(message: &str) -> &str {
    // LLMeshUploadThread::log_upload_error also translates these MAV details.
    match message {
        "MAV_FOUND_DEGENERATE_TRIANGLES" => aurora_i18n::tr!("import-mesh-error-degenerate"),
        "MAV_CONFIRMATION_DATA_MISMATCH" => aurora_i18n::tr!("import-mesh-error-confirmation"),
        "MAV_BLOCK_MISSING" => aurora_i18n::tr!("import-mesh-error-missing"),
        "MAV_UNKNOWN_VERSION" => aurora_i18n::tr!("import-mesh-error-version"),
        _ => message,
    }
}

pub fn error(error: Error) -> String {
    if let Error::Refused(reason) | Error::Uncertain(reason) = &error {
        let mut details = Vec::new();
        if let Some(status) = reason.status {
            details.push(aurora_i18n::tr!("import-error-http", status = status));
        }
        if !reason.identifier.is_empty() {
            details.push(aurora_i18n::tr!("import-error-code", code = &reason.identifier));
        }
        let explanation = server_message(&reason.identifier);
        if explanation != reason.identifier {
            details.push(explanation.to_owned());
        }
        for message in &reason.messages {
            let message = server_message(message).to_owned();
            if !details.contains(&message) {
                details.push(message);
            }
        }
        if reason.messages.is_empty() && explanation == reason.identifier {
            details.push(aurora_i18n::tr!("import-error-no-details").into());
        }
        let heading = if matches!(error, Error::Uncertain(_)) {
            aurora_i18n::tr!("import-unknown-outcome")
        } else {
            aurora_i18n::tr!("import-rejected")
        };
        return format!("{heading}\n{}", details.join("\n"));
    }
    if let Error::PriceChanged(Some(cost)) = error {
        return aurora_i18n::tr!("import-new-price", cost = cost);
    }
    match error {
        Error::Invalid => aurora_i18n::tr!("import-invalid-request"),
        Error::Unavailable => aurora_i18n::tr!("import-service-unavailable"),
        Error::Rejected => aurora_i18n::tr!("import-rejected"),
        Error::MeshPermission => aurora_i18n::tr!("import-mesh-permission-denied"),
        Error::Refused(_) | Error::Uncertain(_) => unreachable!("details handled above"),
        Error::Response => aurora_i18n::tr!("import-invalid-response"),
        Error::Unknown => aurora_i18n::tr!("import-unknown-outcome"),
        Error::Verification => aurora_i18n::tr!("import-unverified"),
        Error::PriceChanged(_) => aurora_i18n::tr!("import-price-changed"),
    }
    .into()
}

fn status(entry: &Entry) -> String {
    match &entry.status {
        Status::Ready => aurora_i18n::tr!("import-ready").into(),
        Status::Preparing => aurora_i18n::tr!("import-preparing").into(),
        Status::Uploading => aurora_i18n::tr!("import-uploading").into(),
        Status::Done(_) => aurora_i18n::tr!("import-done").into(),
        Status::Cancelled => aurora_i18n::tr!("import-cancelled").into(),
        Status::Error(error) => error.clone(),
    }
}

fn file_status(ui: &mut egui::Ui, p: &Palette, entry: &Entry) {
    let response = ui
        .allocate_ui_with_layout(
            Vec2::new(18.0, 26.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| match &entry.status {
                Status::Ready => {}
                Status::Preparing | Status::Uploading => {
                    ui.add(egui::Spinner::new().size(16.0));
                }
                Status::Done(_) => widgets::glyph(ui, "check", p.success, 16.0),
                Status::Cancelled => widgets::glyph(ui, "x", p.muted, 16.0),
                Status::Error(_) => widgets::glyph(ui, "alert-triangle-filled", p.danger, 16.0),
            },
        )
        .response;
    if !matches!(entry.status, Status::Ready) {
        response.on_hover_text(status(entry));
    }
}

fn metadata_controls(ui: &mut egui::Ui, entry: &mut Entry) {
    let mesh = matches!(entry.source, Some(Source::Mesh(_)));
    egui::Grid::new("import_metadata")
        .num_columns(2)
        .spacing(Vec2::new(12.0, 8.0))
        .show(ui, |ui| {
            ui.label(aurora_i18n::tr!("common-name"));
            crate::ui::widgets::restricted_text_field(
                ui,
                true,
                &mut entry.name,
                crate::ui::widgets::TextPolicy::PrintableNoPipe,
                |b, ui| {
                    egui::TextEdit::singleline(b)
                        .desired_width((ui.available_width() - if mesh { 0.0 } else { 100.0 }).clamp(120.0, 360.0))
                        .char_limit(63)
                },
            );
            ui.end_row();
            if !entry.local {
                ui.label(aurora_i18n::tr!("common-description"));
                crate::ui::widgets::restricted_text_field(
                    ui,
                    true,
                    &mut entry.description,
                    crate::ui::widgets::TextPolicy::PrintableNoPipe,
                    |b, ui| {
                        egui::TextEdit::singleline(b)
                            .desired_width((ui.available_width() - if mesh { 0.0 } else { 100.0 }).clamp(120.0, 360.0))
                            .char_limit(127)
                    },
                );
                ui.end_row();
            }
        });
}

fn has_selected_mesh(imports: &Imports) -> bool {
    imports
        .entries
        .iter()
        .any(|entry| imports.choice.accepts(entry) && entry.selected && matches!(entry.source, Some(Source::Mesh(_))))
}

fn mesh_blocked(imports: &Imports, connected: bool, account: Uuid) -> bool {
    connected && has_selected_mesh(imports) && imports.mesh_permission_denied && imports.mesh_permission_account == account
}

fn start_action(choice: Choice) -> Action {
    if choice == Choice::Bulk {
        Action::Start
    } else {
        Action::StartFor(choice)
    }
}

fn price_label(imports: &Imports, prices: &Prices, connected: bool, account: Uuid) -> String {
    if imports.choice == Choice::Local {
        return aurora_i18n::tr!("import-local-free").into();
    }
    if !connected {
        return aurora_i18n::tr!("import-price-unavailable").into();
    }
    if mesh_blocked(imports, connected, account) {
        return aurora_i18n::tr!("import-mesh-account-denied").into();
    }
    if let Some(cost) = imports.total(prices) {
        return aurora_i18n::tr!("import-total", cost = cost);
    }
    if imports
        .entries
        .iter()
        .any(|entry| imports.choice.accepts(entry) && entry.selected && matches!(entry.status, Status::Error(_)))
    {
        return aurora_i18n::tr!("import-fix-errors-before-upload").into();
    }
    if has_selected_mesh(imports) {
        return aurora_i18n::tr!("import-mesh-fee-required").into();
    }
    aurora_i18n::tr!("import-price-pending").into()
}

pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    imports: &mut Imports,
    prefs: &mut Preferences,
    world: &crate::world::World,
    inventory_prefs: &crate::ui::inventory::InventoryPreferences,
) -> Vec<Action> {
    #[cfg(test)]
    ctx.data_mut(|data| data.remove::<(egui::Rect, egui::Rect, bool)>(egui::Id::unique("import_upload_action")));
    let mut actions = Vec::new();
    let old_permissions = prefs.clone();
    if imports.choice != Choice::Local {
        imports.choice = Choice::Bulk;
    }
    imports.sync_destinations(prefs, world, inventory_prefs);
    imports.reconcile_active();
    let prices = if imports.demo_started {
        imports.demo_prices()
    } else {
        world.login.as_ref().map(|login| Prices::from_login(&login.raw)).unwrap_or_default()
    };
    let prices = prices.with_fallback(world.upload_cost);
    launcher::show(ctx, imports);
    inspector::show(ctx, p, imports, prefs, world, inventory_prefs, &prices, &mut actions);
    for choice in windows::TYPES {
        if imports.window_open(choice) {
            let mut window_actions = Vec::new();
            imports.with_window(choice, |imports| {
                inspector::show(ctx, p, imports, prefs, world, inventory_prefs, &prices, &mut window_actions);
            });
            actions.extend(window_actions.into_iter().map(|action| match action {
                Action::Files => Action::Choose(choice),
                Action::Resume => Action::ResumeFor(choice),
                action => action,
            }));
        }
    }
    launcher::keep_accessible(ctx, imports);
    if prefs.permissions_for(Kind::Mesh) != old_permissions.permissions_for(Kind::Mesh) {
        for entry in &mut imports.entries {
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                draft.invalidate_quote();
                entry.preview_generation += 1;
            }
        }
    }
    if imports.confirm {
        let choice = imports.confirm_choice.unwrap_or(imports.choice);
        imports.with_choice(choice, |imports| {
            let modal = widgets::Modal::new(egui::Id::unique("import_confirmation")).show(ctx, |ui| {
                ui.set_width(380.0_f32.min(ctx.content_rect().width() - 60.0).max(180.0));
                widgets::section_header(ui, p, "file-upload-filled", aurora_i18n::tr!("import-confirm-title"));
                // A free upload only gets here for its folders: no price to confirm.
                if let Some(estimate) = imports.estimate(&prices).filter(|estimate| estimate.cost != 0) {
                    ui.label(aurora_i18n::tr!("import-confirm-price", cost = estimate.cost));
                    show_sound_pieces(ui, estimate.sound_pieces);
                    if imports.has_shared_textures() {
                        ui.label(aurora_i18n::tr!("import-confirm-shared-textures"));
                    }
                }
                if imports.folders.active() && !imports.folder_plan_ready(world) {
                    ui.label(aurora_i18n::tr!("import-folders-auto-create"));
                }
                ui.horizontal(|ui| {
                    let size = Vec2::new(0.0, 26.0);
                    let upload = aurora_i18n::tr!("import-upload");
                    let start = action_button(ui, p, "file-upload-filled", upload, ActionKind::Primary, size);
                    #[cfg(test)]
                    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("import_confirm_upload"), start.rect));
                    if start.clicked() {
                        actions.push(start_action(choice));
                        imports.confirm = false;
                    }
                    if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                        imports.confirm = false;
                    }
                });
            });
            if modal.should_close() {
                imports.confirm = false;
            }
        });
        if !imports.confirm {
            imports.confirm_choice = None;
        }
    }
    #[cfg(feature = "motion-capture")]
    if !imports.confirm
        && !imports.busy()
        && imports.quick.is_none()
        && let Some(ids) = imports.webcam_confirm.clone()
    {
        let count = ids
            .iter()
            .filter(|id| {
                imports
                    .entries
                    .iter()
                    .any(|entry| entry.id == **id && entry.selected && matches!(entry.status, super::Status::Ready))
            })
            .count();
        let cost = if count == ids.len() {
            imports.with_choice(Choice::Bulk, |imports| imports.with_only(&ids, |imports| imports.total(&prices)))
        } else {
            None
        };
        let mut submitted = false;
        let mut canceled = false;
        let modal = widgets::Modal::new(egui::Id::unique("webcam_gesture_upload")).show(ctx, |ui| {
            ui.set_width(380.0_f32.min(ctx.content_rect().width() - 60.0).max(180.0));
            widgets::section_header(ui, p, "file-upload-filled", &aurora_i18n::tr!("webcam-gesture-confirm-title"));
            ui.label(aurora_i18n::tr!("webcam-gesture-confirm-skip", count = ids.len()));
            if let Some(cost) = cost {
                ui.label(if cost == 0 {
                    aurora_i18n::tr!("webcam-gesture-confirm-free").to_string()
                } else {
                    aurora_i18n::tr!("import-confirm-price", cost = cost).to_string()
                });
                if cost > 0 && world.balance.is_none_or(|balance| balance < cost) {
                    ui.label(aurora_i18n::tr!("import-insufficient-balance"));
                }
            } else {
                ui.label(aurora_i18n::tr!("import-price-unavailable"));
            }
            ui.horizontal_wrapped(|ui| {
                if let Some(cost) = cost
                    && ui
                        .add_enabled(
                            cost == 0 || world.balance.is_some_and(|balance| balance >= cost),
                            egui::Button::new(aurora_i18n::tr!("webcam-gesture-confirm-upload")),
                        )
                        .clicked()
                {
                    actions.push(Action::StartWebcam(ids.clone(), cost));
                    submitted = true;
                }
                canceled = ui.button(aurora_i18n::tr!("common-cancel")).clicked();
            });
        });
        if submitted || canceled || modal.should_close() {
            imports.webcam_confirm = None;
        }
        if !submitted && (canceled || modal.should_close()) {
            imports.entries.retain(|entry| !ids.contains(&entry.id));
            imports.reconcile_active();
            actions.push(Action::CancelWebcam);
        }
    }
    quick_question(ctx, p, imports, prefs, world, &prices, &mut actions);
    zoom::show(ctx, p, imports, &mut actions);
    actions
}

/// A quick import's question (`quick::Ask`): its price, its image size
/// with both prices, or its images' preview; closing it cancels.
fn quick_question(
    ctx: &egui::Context,
    p: &Palette,
    imports: &mut Imports,
    prefs: &Preferences,
    world: &crate::world::World,
    prices: &Prices,
    actions: &mut Vec<Action>,
) {
    use super::quick::{Answer, Ask};
    let Some((choice, ask)) = imports.quick.as_ref().and_then(|quick| Some((quick.choice, quick.ask?))) else {
        return;
    };
    if matches!(ask, Ask::Preview { .. }) {
        quick_preview(ctx, p, imports, prefs, world, prices, actions);
        return;
    }
    let affordable = |cost: i32| cost == 0 || world.balance.is_some_and(|balance| balance >= cost);
    let mut answer = None;
    let modal = widgets::Modal::new(egui::Id::unique("import_quick_question")).show(ctx, |ui| {
        ui.set_width(380.0_f32.min(ctx.content_rect().width() - 60.0).max(180.0));
        let title = match choice {
            Choice::Material => aurora_i18n::tr!("toolbar-import-materials"),
            Choice::Sound => aurora_i18n::tr!("toolbar-import-sounds"),
            _ => aurora_i18n::tr!("toolbar-import-textures"),
        };
        widgets::section_header(ui, p, "file-upload-filled", title);
        let size = Vec2::new(0.0, 26.0);
        match ask {
            Ask::Preview { .. } => {}
            Ask::Price { count, cost, sound_pieces } => {
                ui.label(match choice {
                    Choice::Material => aurora_i18n::tr!("import-quick-materials", count = count, cost = cost),
                    Choice::Sound => aurora_i18n::tr!("import-quick-sounds", count = count, cost = cost),
                    _ => aurora_i18n::tr!("import-quick-textures", count = count, cost = cost),
                });
                show_sound_pieces(ui, sound_pieces);
                let short = !affordable(cost);
                if short {
                    ui.label(RichText::new(aurora_i18n::tr!("import-insufficient-balance")).color(p.danger));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let ok = action_button_if(ui, p, "check", aurora_i18n::tr!("common-ok"), ActionKind::Primary, size, !short);
                    #[cfg(test)]
                    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("import_quick_ok"), ok.rect));
                    if ok.clicked() {
                        answer = Some(Answer::Upload(None));
                    }
                    let cancel = action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size);
                    #[cfg(test)]
                    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("import_quick_cancel"), cancel.rect));
                    if cancel.clicked() {
                        answer = Some(Answer::Cancel);
                    }
                });
            }
            Ask::Size { count, small, large } => {
                ui.label(match choice {
                    Choice::Material => aurora_i18n::tr!("import-quick-materials-size", count = count),
                    _ => aurora_i18n::tr!("import-quick-textures-size", count = count),
                });
                if !affordable(small) {
                    ui.label(RichText::new(aurora_i18n::tr!("import-insufficient-balance")).color(p.danger));
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    // the shared size limit's choice is the main one
                    for (big, pixels, cost) in [(false, 1024, small), (true, 2048, large)] {
                        let kind = if big != prefs.limit_texture_size {
                            ActionKind::Primary
                        } else {
                            ActionKind::Flat
                        };
                        let label = aurora_i18n::tr!("import-quick-size-choice", size = pixels, cost = cost);
                        let button = action_button_if(ui, p, "photo-filled", &label, kind, size, affordable(cost));
                        #[cfg(test)]
                        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(("import_quick_size", big)), button.rect));
                        if button.clicked() {
                            answer = Some(Answer::Upload(Some(big)));
                        }
                    }
                    if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                        answer = Some(Answer::Cancel);
                    }
                });
            }
        }
    });
    if answer.is_none() && modal.should_close() {
        answer = Some(Answer::Cancel);
    }
    if let Some(answer) = answer {
        actions.push(Action::Quick(answer));
    }
}

/// The quick texture import's preview when the settings ask for it
/// (`Preferences::quick_preview`), Firestorm's LLFloaterImagePreview
/// (llfloaterimagepreview.cpp, floater_image_preview.xml), shown even for a
/// free upload: the name and description, the "Preview image as" choice, the
/// picture, its uploaded size, then Upload (L$N) and Cancel. Several images
/// are shown one at a time and go up together, for the price of them all.
/// An image larger than 1024 also has its size choice. Closing it cancels.
fn quick_preview(
    ctx: &egui::Context,
    p: &Palette,
    imports: &mut Imports,
    prefs: &Preferences,
    world: &crate::world::World,
    prices: &Prices,
    actions: &mut Vec<Action>,
) {
    use super::quick::Answer;
    let Some((ids, shown)) = imports.quick_preview() else {
        return;
    };
    let index = ids.iter().position(|id| *id == shown).unwrap_or(0);
    let count = ids.len();
    let cost = imports
        .quick_estimate(&ids, Choice::Texture, prices, None)
        .map(|estimate| estimate.cost);
    let affordable = cost.is_some_and(|cost| cost == 0 || world.balance.is_some_and(|balance| balance >= cost));
    let mut answer = None;
    let mut step = 0;
    // draggable, as Firestorm's LLFloaterImagePreview is a floater
    let modal = widgets::Modal::new(egui::Id::unique("import_quick_preview"))
        .movable()
        .show(ctx, |ui| {
            ui.set_width(360.0_f32.min(ctx.content_rect().width() - 60.0).max(180.0));
            widgets::section_header(ui, p, "file-upload-filled", aurora_i18n::tr!("toolbar-import-textures"));
            if count > 1 {
                ui.horizontal(|ui| {
                    if widgets::icon_button(ui, p, "caret-left-filled", aurora_i18n::tr!("common-previous"), index > 0) {
                        step = -1;
                    }
                    ui.label(aurora_i18n::tr!("import-quick-preview-position", index = index + 1, count = count));
                    if widgets::icon_button(ui, p, "caret-right-filled", aurora_i18n::tr!("common-next"), index + 1 < count) {
                        step = 1;
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(entry) = imports.entries.iter_mut().find(|entry| entry.id == shown) {
                apply_preview_colors(&mut entry.view, p, prefs);
                metadata_controls(ui, entry);
                ui.add_space(8.0);
                if matches!(&entry.source, Some(Source::Texture(image)) if image.width.max(image.height) > 1024) {
                    image_size_limit(ui, entry, prefs);
                    ui.add_space(4.0);
                }
                if let Some(Source::Texture(image)) = &entry.source {
                    texture(
                        ui,
                        p,
                        entry.id,
                        image,
                        entry.empty_alpha,
                        &mut entry.options,
                        &entry.preview,
                        actions,
                        &mut entry.preview_generation,
                        &mut entry.texture_target,
                        &entry.model,
                        &mut entry.view,
                    );
                }
            }
            if cost.is_some_and(|cost| cost != 0) && !affordable {
                ui.label(RichText::new(aurora_i18n::tr!("import-insufficient-balance")).color(p.danger));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let size = Vec2::new(0.0, 26.0);
                let label = aurora_i18n::tr!("import-quick-preview-upload", count = count, cost = cost.unwrap_or(0));
                let ok = action_button_if(ui, p, "file-upload-filled", &label, ActionKind::Primary, size, affordable);
                #[cfg(test)]
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique("import_quick_ok"), ok.rect));
                if ok.clicked() {
                    answer = Some(Answer::Upload(None));
                }
                let cancel = action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size);
                #[cfg(test)]
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique("import_quick_cancel"), cancel.rect));
                if cancel.clicked() {
                    answer = Some(Answer::Cancel);
                }
            });
        });
    if step != 0 {
        imports.quick_preview_step(step);
    }
    if answer.is_none() && modal.should_close() {
        answer = Some(Answer::Cancel);
    }
    if let Some(answer) = answer {
        actions.push(Action::Quick(answer));
    }
}

fn show_sound_pieces(ui: &mut egui::Ui, pieces: Option<usize>) {
    if let Some(count) = pieces {
        ui.label(aurora_i18n::tr!("import-confirm-sound-pieces", count = count));
    }
}

fn lod_label(level: usize) -> &'static str {
    match level {
        3 => aurora_i18n::tr!("import-lod-high"),
        2 => aurora_i18n::tr!("import-lod-medium"),
        1 => aurora_i18n::tr!("import-lod-low"),
        _ => aurora_i18n::tr!("import-lod-lowest"),
    }
}

// LLFloaterModelPreview color swatches; Aurora's palette supplies defaults
// so previews follow the active theme until a color is explicitly saved.
fn preview_colors(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences) {
    fold(ui, p, aurora_i18n::tr!("import-preview-colors"), false, |ui| {
        preview_colors_fields(ui, p, prefs);
    });
}

fn preview_colors_fields(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences) {
    for (label, stored, default) in [
        (
            aurora_i18n::tr!("import-preview-background"),
            &mut prefs.preview_background,
            p.field,
        ),
        (aurora_i18n::tr!("import-edges"), &mut prefs.preview_edges, p.teal),
        (
            aurora_i18n::tr!("import-preview-physics-fill"),
            &mut prefs.preview_physics_fill,
            p.teal,
        ),
        (
            aurora_i18n::tr!("import-preview-physics-edges"),
            &mut prefs.preview_physics_edges,
            p.ink,
        ),
        (
            aurora_i18n::tr!("import-preview-degenerate-fill"),
            &mut prefs.preview_degenerate_fill,
            p.danger,
        ),
        (
            aurora_i18n::tr!("import-preview-degenerate-edges"),
            &mut prefs.preview_degenerate_edges,
            p.warn,
        ),
    ] {
        ui.horizontal(|ui| {
            // stored as straight sRGB components in 0..=1
            let mut srgba = color32(stored.unwrap_or_else(|| palette_color(default))).to_srgba_unmultiplied();
            let response = widgets::color_button(ui, p, ("import_preview_color", label), &mut srgba, true);
            ui.ctx()
                .data_mut(|data| data.insert_temp(egui::Id::unique(("import_preview_swatch", label)), (response.id, response.rect)));
            if response.changed() {
                *stored = Some(srgba.map(|v| f32::from(v) / 255.0));
            }
            ui.label(label);
        });
    }
    if flat_button(ui, p, aurora_i18n::tr!("common-reset")).clicked() {
        prefs.preview_background = None;
        prefs.preview_edges = None;
        prefs.preview_physics_fill = None;
        prefs.preview_physics_edges = None;
        prefs.preview_degenerate_fill = None;
        prefs.preview_degenerate_edges = None;
    }
}

fn preview_colors_button(ui: &mut egui::Ui, p: &Palette, id: Uuid, prefs: &mut Preferences) {
    let key = egui::Id::unique(("import_preview_colors_open", id));
    let position = ui.next_widget_position();
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique(("import_preview_palette", id)),
            egui::Rect::from_min_size(position, Vec2::splat(20.0)),
        )
    });
    let mut open = ui.ctx().data(|data| data.get_temp::<bool>(key)).unwrap_or(false);
    if widgets::icon_button(ui, p, "palette-filled", aurora_i18n::tr!("import-preview-colors"), true) {
        open = !open;
    }
    if open {
        let mut floater = Floater::new(
            "import_preview_colors",
            aurora_i18n::tr!("import-preview-colors"),
            position + Vec2::new(250.0, 24.0),
            Vec2::new(330.0, 310.0),
        )
        .fixed()
        .auto_height();
        floater.min_size = Vec2::new(300.0, 290.0);
        floater.show(ui.ctx(), p, &mut open, |ui| {
            preview_colors_fields(ui, p, prefs);
        });
        if open {
            ui.ctx()
                .move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("import_preview_colors")));
        }
    }
    ui.ctx().data_mut(|data| data.insert_temp(key, open));
}

fn apply_preview_colors(view: &mut aurora_render::preview::View, p: &Palette, prefs: &Preferences) {
    view.background = prefs.preview_background.unwrap_or_else(|| palette_color(p.field));
    view.edge_color = prefs.preview_edges.unwrap_or_else(|| palette_color(p.teal));
    view.ambient = [0.2; 3];
    view.diagnostic_colors = [
        linear_color(prefs.preview_degenerate_fill.unwrap_or_else(|| palette_color(p.danger))),
        prefs.preview_degenerate_edges.unwrap_or_else(|| palette_color(p.warn)),
    ];
}

fn palette_color(color: egui::Color32) -> [f32; 4] {
    color.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0)
}
fn color32(color: [f32; 4]) -> egui::Color32 {
    let [r, g, b, a] = color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}
fn linear_color(color: [f32; 4]) -> [f32; 4] {
    // The egui preview target stores gamma RGB. PBR factors use linear RGB.
    egui::Rgba::from(color32(color)).to_rgba_unmultiplied()
}
fn image_size_limit(ui: &mut egui::Ui, entry: &mut Entry, prefs: &Preferences) {
    let old = entry.image_size_limit;
    ui.horizontal_wrapped(|ui| {
        ui.label(if matches!(entry.source, Some(Source::Texture(_))) {
            aurora_i18n::tr!("import-image-size-single")
        } else {
            aurora_i18n::tr!("import-image-size-limit")
        });
        let label = |limit| match limit {
            ImageSizeLimit::Default => aurora_i18n::tr!("import-image-size-inherit", size = limit.maximum(prefs.limit_texture_size)),
            limit => aurora_i18n::tr!("import-image-size-pixels", size = limit.maximum(prefs.limit_texture_size)),
        };
        let response = egui::ComboBox::from_id_salt(("import_image_size_limit", entry.id))
            .width(210.0)
            .selected_text(label(entry.image_size_limit))
            .show_ui(ui, |ui| {
                for limit in [ImageSizeLimit::Default, ImageSizeLimit::Size1024, ImageSizeLimit::Size2048] {
                    let response = selection(ui, &mut entry.image_size_limit, limit, label(limit));
                    #[cfg(test)]
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(egui::Id::unique(("import_image_size_choice", entry.id, limit)), response.rect);
                    });
                    let _ = response;
                }
            })
            .response
            .on_hover_text(aurora_i18n::tr!("import-image-size-inherit-help"));
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique(("import_image_size_limit", entry.id)), response.rect);
        });
        let _ = response;
    });
    if old != entry.image_size_limit {
        entry.sync_image_size(prefs.limit_texture_size);
    }
}

fn texture(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    image: &DecodedImage,
    empty_alpha: bool,
    options: &mut import_texture::Options,
    preview: &Option<egui::TextureHandle>,
    actions: &mut Vec<Action>,
    generation: &mut u64,
    target: &mut usize,
    model: &Option<Arc<aurora_render::preview::Model>>,
    view: &mut aurora_render::preview::View,
) {
    widgets::section_header(ui, p, "photo-filled", aurora_i18n::tr!("import-preview"));
    let old = *options;
    let old_target = *target;
    let labels = [
        aurora_i18n::tr!("import-preview-image"),
        aurora_i18n::tr!("import-preview-hair"),
        aurora_i18n::tr!("import-preview-female-head"),
        aurora_i18n::tr!("import-preview-female-upper"),
        aurora_i18n::tr!("import-preview-female-lower"),
        aurora_i18n::tr!("import-preview-male-head"),
        aurora_i18n::tr!("import-preview-male-upper"),
        aurora_i18n::tr!("import-preview-male-lower"),
        aurora_i18n::tr!("import-preview-skirt"),
        aurora_i18n::tr!("import-preview-sculpt"),
    ];
    egui::ComboBox::from_id_salt("import_texture_target")
        .selected_text(labels[(*target).min(9)])
        .show_ui(ui, |ui| {
            for (index, label) in labels.into_iter().enumerate() {
                selection(ui, target, index, label);
            }
        });
    let (width, height) = import_texture::dimensions(image.width, image.height, *options);
    ui.label(aurora_i18n::tr!("import-texture-size", width = width, height = height));
    if width * height <= 128 * 128 {
        checkbox(ui, p, &mut options.lossless_small, aurora_i18n::tr!("import-lossless"));
    }
    if empty_alpha {
        checkbox(ui, p, &mut options.strip_alpha, aurora_i18n::tr!("import-strip-alpha"));
    }
    if old != *options || old_target != *target {
        *generation += 1;
        actions.push(Action::Preview(id));
    }
    if *target != 0 {
        if let Some(model) = model {
            let response = aurora_render::preview::paint(
                ui,
                ui.scope_id().with(("texture_preview", id)),
                model.clone(),
                view,
                Vec2::new(ui.available_width(), 260.0),
            );
            widgets::local_texture::paint(ui, p, response.rect);
            preview_camera_controls(ui, p, view);
        } else {
            ui.spinner();
        }
    } else if let Some(texture) = preview {
        let size = texture.size_vec2();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 170.0), egui::Sense::drag());
        let painter = ui.painter().with_clip_rect(rect);
        for y in 0..(rect.height() / 16.0).ceil() as i32 {
            for x in 0..(rect.width() / 16.0).ceil() as i32 {
                painter.rect_filled(
                    egui::Rect::from_min_size(rect.min + Vec2::new(x as f32 * 16.0, y as f32 * 16.0), Vec2::splat(16.0)),
                    0.0,
                    if (x + y) % 2 == 0 { p.field } else { p.raised },
                );
            }
        }
        if response.dragged() {
            let delta = ui.input(|i| i.pointer.delta());
            view.pan[0] += delta.x;
            view.pan[1] += delta.y;
        }
        if response.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel != 0.0 {
                view.distance = (view.distance * (-wheel * 0.002).exp()).clamp(0.2, 20.0);
                ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
            }
        }
        if response.double_clicked() {
            view.distance = 3.0;
            view.pan = [0.0; 2];
        }
        let scale = (rect.width() / size.x).min(rect.height() / size.y) * 3.0 / view.distance;
        let image_rect = egui::Rect::from_center_size(rect.center() + Vec2::from(view.pan), size * scale);
        painter.image(
            texture.id(),
            image_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            widgets::PICTURE_TINT,
        );
        widgets::local_texture::paint(ui, p, rect);
    } else {
        ui.spinner();
    }
}

fn animation_model_controls(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    model: &super::animation_model::Selection,
    saved: &[super::animation_model::Saved],
    actions: &mut Vec<Action>,
) {
    ui.label(aurora_i18n::tr!("import-animation-model"));
    let mut selected = model.saved;
    let name = saved
        .iter()
        .find(|saved| Some(saved.id) == selected)
        .map(|saved| saved.name.as_str())
        .or_else(|| {
            model
                .current
                .as_ref()
                .and_then(|current| current.path.file_stem())
                .and_then(|name| name.to_str())
        })
        .unwrap_or(aurora_i18n::tr!("import-animation-model-default"));
    if ui
        .ctx()
        .data(|data| data.get_temp::<bool>(egui::Id::unique(("animation_model_list_open", id))))
        .unwrap_or(false)
    {
        // Scripted captures keep the list visible after startup focus changes.
        // Any human interaction returns the demo to ordinary popup behaviour.
        if ui.input(|input| {
            input.pointer.any_pressed()
                || input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Key { pressed: true, .. }))
        }) {
            ui.ctx()
                .data_mut(|data| data.remove_temp::<bool>(egui::Id::unique(("animation_model_list_open", id))));
        } else {
            egui::Popup::open_id(
                ui.ctx(),
                ui.make_persistent_id(egui::IdSalt::new(("animation_models", id))).with("popup"),
            );
        }
    }
    let list = egui::ComboBox::from_id_salt(("animation_models", id))
        .width(ui.available_width())
        .selected_text(name)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            if selection(ui, &mut selected, None, aurora_i18n::tr!("import-animation-model-default")).clicked() {
                ui.close();
            }
            for saved in saved {
                ui.push_id(saved.id, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 26.0),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let label = aurora_i18n::tr!("import-animation-model-remove", name = saved.name.clone());
                            let remove =
                                action_button(ui, p, "trash-filled", "", ActionKind::Flat, Vec2::splat(26.0)).on_hover_text(&label);
                            remove.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
                            let row =
                                selection(ui, &mut selected, Some(saved.id), &saved.name).on_hover_text(saved.path.display().to_string());
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(egui::Id::unique(("animation_model_remove", id, saved.id)), remove.rect);
                                data.insert_temp(egui::Id::unique(("animation_model_row", id, saved.id)), row.rect);
                            });
                            if remove.clicked() {
                                actions.push(Action::RemoveAnimationModel(saved.id));
                            }
                            if row.clicked() {
                                ui.close();
                            }
                        },
                    );
                });
            }
        })
        .response
        .on_hover_text(aurora_i18n::tr!("import-animation-model-help"));
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("animation_model_list", id)), list.rect));
    if selected != model.saved {
        if let Some(saved) = selected {
            actions.push(Action::SelectAnimationModel(id, saved));
        } else {
            actions.push(Action::DefaultAnimationModel(id));
        }
    }
    ui.horizontal(|ui| {
        let choose = tool_button(ui, p, aurora_i18n::tr!("import-animation-model-choose"), !model.pending);
        if choose.clicked() {
            actions.push(Action::AnimationModel(id));
        }
        let reset = tool_button(
            ui,
            p,
            aurora_i18n::tr!("import-animation-model-default"),
            model.current.is_some() || model.pending,
        );
        if reset.clicked() {
            actions.push(Action::DefaultAnimationModel(id));
        }
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique(("animation_model_choose", id)), choose.rect);
            data.insert_temp(egui::Id::unique(("animation_model_reset", id)), reset.rect);
        });
        if model.pending {
            ui.spinner();
        }
    });
    if let Some(error) = &model.error {
        ui.label(RichText::new(error).small().color(p.danger));
        ui.label(
            RichText::new(aurora_i18n::tr!("import-animation-model-kept"))
                .small()
                .color(p.muted),
        );
    }
}

fn animation_transport(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    player: &mut super::animation::Player,
    animation: &Animation,
    preview_on_avatar: &mut bool,
) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.horizontal_wrapped(|ui| {
        if flat_button(ui, p, aurora_i18n::tr!("common-play")).clicked() {
            actions.push(Action::Play(id, true));
        }
        if flat_button(ui, p, aurora_i18n::tr!("common-stop")).clicked() {
            player.playing = false;
            player.seek(0.0);
            actions.push(Action::Play(id, false));
        }
        if flat_button(ui, p, aurora_i18n::tr!("import-pause")).clicked() {
            player.playing = !player.playing;
        }
    });
    let mut position = animation.local_time(f64::from(player.position)) as f32;
    if ui
        .add(egui::Slider::new(&mut position, 0.0..=animation.duration).suffix(" s"))
        .changed()
    {
        player.seek(position);
    }
    checkbox(ui, p, preview_on_avatar, aurora_i18n::tr!("import-preview-own-avatar"));
    actions
}

fn animation_controls(ui: &mut egui::Ui, p: &Palette, animation: &mut Animation, bvh: Option<&BvhInfo>, joint_count: usize) {
    widgets::section_header(
        ui,
        p,
        "adjustments-filled",
        if bvh.is_some() {
            aurora_i18n::tr!("import-animation-settings")
        } else {
            aurora_i18n::tr!("import-animation")
        },
    );
    ui.label(
        RichText::new(aurora_i18n::tr!(
            "import-animation-info",
            duration = format!("{:.3}", animation.duration),
            joints = joint_count
        ))
        .small()
        .color(p.muted),
    );
    if let Some(bvh) = bvh {
        ui.label(
            RichText::new(aurora_i18n::tr!(
                "import-animation-frames",
                frames = bvh.frames,
                rate = format!("{:.2}", if bvh.frame_time > 0.0 { 1.0 / bvh.frame_time } else { 0.0 })
            ))
            .small()
            .color(p.muted),
        );
    }
    ui.add_space(12.0);
    egui::Grid::new("animation_identity")
        .num_columns(2)
        .spacing(Vec2::new(12.0, 8.0))
        .show(ui, |ui| {
            ui.label(aurora_i18n::tr!("import-priority"));
            egui::ComboBox::from_id_salt("animation_priority")
                .selected_text(animation.base_priority.to_string())
                .show_ui(ui, |ui| {
                    for priority in 0..=6 {
                        selection(ui, &mut animation.base_priority, priority, priority.to_string());
                    }
                });
            ui.end_row();
            ui.label(aurora_i18n::tr!("import-animation-hands"));
            let hands = super::animation::hands();
            egui::ComboBox::from_id_salt("animation_hand")
                .width(180.0)
                .selected_text(hands[(animation.hand_pose as usize).min(13)])
                .show_ui(ui, |ui| {
                    for (index, label) in hands.into_iter().enumerate() {
                        selection(ui, &mut animation.hand_pose, index as u32, label);
                    }
                });
            ui.end_row();
            ui.label(aurora_i18n::tr!("import-animation-expression"));
            let emotes = super::animation::emotes();
            egui::ComboBox::from_id_salt("animation_emote")
                .width(180.0)
                .selected_text(
                    emotes
                        .iter()
                        .find(|(name, _, _)| *name == animation.emote_name)
                        .map(|(_, _, label)| *label)
                        .unwrap_or(aurora_i18n::tr!("import-emote-none")),
                )
                .show_ui(ui, |ui| {
                    for (name, _, label) in emotes {
                        selection(ui, &mut animation.emote_name, name.into(), label);
                    }
                });
            ui.end_row();
        });
    ui.add_space(12.0);
    checkbox(ui, p, &mut animation.looping, aurora_i18n::tr!("import-loop"));
    ui.add_enabled_ui(animation.looping, |ui| {
        egui::Grid::new("animation_loop")
            .num_columns(if bvh.is_some() { 4 } else { 3 })
            .spacing(Vec2::new(10.0, 8.0))
            .show(ui, |ui| {
                ui.label("");
                ui.label(RichText::new(aurora_i18n::tr!("import-animation-seconds")).small().color(p.muted));
                ui.label(RichText::new("%").small().color(p.muted));
                if bvh.is_some() {
                    ui.label(RichText::new(aurora_i18n::tr!("import-animation-frame")).small().color(p.muted));
                }
                ui.end_row();
                for (label, value) in [
                    (aurora_i18n::tr!("import-loop-in"), &mut animation.loop_in),
                    (aurora_i18n::tr!("import-loop-out"), &mut animation.loop_out),
                ] {
                    ui.label(label);
                    ui.add_sized(
                        Vec2::new(64.0, 26.0),
                        egui::DragValue::new(value)
                            .range(0.0..=animation.duration)
                            .speed(bvh.map_or(0.01, |info| info.frame_time))
                            .fixed_decimals(3),
                    );
                    let mut percent = if animation.duration > 0.0 {
                        *value / animation.duration * 100.0
                    } else {
                        0.0
                    };
                    if ui
                        .add_sized(
                            Vec2::new(58.0, 26.0),
                            egui::DragValue::new(&mut percent).range(0.0..=100.0).fixed_decimals(1),
                        )
                        .changed()
                    {
                        *value = percent / 100.0 * animation.duration;
                    }
                    if let Some(bvh) = bvh {
                        let mut frame = if bvh.frame_time > 0.0 {
                            (*value / bvh.frame_time).round() as usize
                        } else {
                            0
                        };
                        if ui
                            .add_sized(
                                Vec2::new(52.0, 26.0),
                                egui::DragValue::new(&mut frame).range(0..=bvh.frames.saturating_sub(2)),
                            )
                            .changed()
                        {
                            *value = frame as f32 * bvh.frame_time;
                        }
                    }
                    ui.end_row();
                }
            });
        animation.loop_out = animation.loop_out.max(animation.loop_in);
    });
    ui.add_space(12.0);
    egui::Grid::new("animation_ease")
        .num_columns(2)
        .spacing(Vec2::new(12.0, 8.0))
        .show(ui, |ui| {
            for (label, value) in [
                (aurora_i18n::tr!("import-ease-in"), &mut animation.ease_in),
                (aurora_i18n::tr!("import-ease-out"), &mut animation.ease_out),
            ] {
                ui.label(label);
                ui.add(
                    egui::DragValue::new(value)
                        .range(
                            0.0..=if animation.looping {
                                super::animation::MAX_LOOP_FADE_INPUT
                            } else {
                                animation.duration
                            },
                        )
                        .clamp_existing_to_range(!animation.looping)
                        .suffix(" s")
                        .speed(0.01)
                        .fixed_decimals(3),
                );
                ui.end_row();
            }
        });
}

fn map_label(slot: usize) -> &'static str {
    match slot {
        0 => aurora_i18n::tr!("import-base-color"),
        1 => aurora_i18n::tr!("import-normal"),
        2 => aurora_i18n::tr!("import-metallic-roughness"),
        _ => aurora_i18n::tr!("import-emissive"),
    }
}
fn camera_hint(ui: &mut egui::Ui, p: &Palette) {
    ui.label(RichText::new(aurora_i18n::tr!("import-preview-gestures")).color(p.muted));
}
fn preview_camera_controls(ui: &mut egui::Ui, p: &Palette, view: &mut aurora_render::preview::View) -> egui::Response {
    let response = action_button(
        ui,
        p,
        "refresh",
        aurora_i18n::tr!("import-preview-reset-view"),
        ActionKind::Flat,
        Vec2::new(0.0, 26.0),
    )
    .on_hover_text(aurora_i18n::tr!("import-preview-camera-help"));
    if response.clicked() {
        view.reset_camera();
    }
    response
}
fn alpha_name(mode: aurora_assets::AlphaMode) -> &'static str {
    match mode {
        aurora_assets::AlphaMode::Opaque => aurora_i18n::tr!("import-alpha-opaque"),
        aurora_assets::AlphaMode::Blend => aurora_i18n::tr!("import-alpha-blend"),
        aurora_assets::AlphaMode::Mask => aurora_i18n::tr!("import-alpha-mask"),
    }
}
