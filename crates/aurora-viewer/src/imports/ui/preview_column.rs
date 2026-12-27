// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llpreviewtexture.cpp, newview/llfloaterimagepreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The import window's full-height preview column: the selected item as it
//! will look once uploaded, on the stage the AO window's preview and Inspect
//! use (`ui::object_stage`): edge to edge, lit as in a photo studio on its
//! ground, its view switches over its top, its levels or playback over its
//! foot on a blurred fade, and the stage's own bar of buttons under them
//! (human request, 2026-11-29).
//! The settings that change the asset stay in the middle column; what only
//! changes how it is shown (a view, a shape, a base pose, the camera) lives
//! here.

use super::*;

/// The checkerboard behind a picture with transparency.
const CHECKER: f32 = 16.0;
/// The floating tools' distance from the column's sides, and their height.
const INSET: f32 = 12.0;
const BAR: f32 = 28.0;
/// The tools' top: centred on the Add files row and the first card's title,
/// which start at the columns' top margin (human request, round 14 grid
/// test)
const BAR_TOP: f32 = super::studio::COLUMN_TOP as f32 + (super::studio::ADD_ROW - BAR) / 2.0;
/// The room kept over the model for those tools.
const TOOLS_ROOM: f32 = BAR_TOP + BAR + 12.0;
/// The stage's bar of buttons at its foot, and its distance from the edges
/// (`ui::object_stage`).
const STAGE_BAR: f32 = 34.0;
const EDGE: f32 = 8.0;
/// How far above the caption the fade to the ground starts, and how blurred
/// the picture is under it: the AO window's preview's.
const FADE: f32 = 36.0;
const VEIL_DEPTH: f32 = 4.0;
const LIGHT: &str = "import_stage_light";
/// The row of the model menu under a mesh's views.
const MODEL_ROW: f32 = BAR + 8.0;
/// The most a mesh's level strip takes, centred at the stage's foot.
const LEVELS_WIDE: f32 = 440.0;

pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    imports: &mut Imports,
    prefs: &mut Preferences,
    prices: &Prices,
    actions: &mut Vec<Action>,
) {
    let full = ui.available_rect_before_wrap();
    let loading_demo = imports.demo_mode == "material-loading";
    // what the caption over the stage says: the item's figures
    let caption = imports
        .active
        .and_then(|id| imports.entries.iter().find(|e| e.id == id))
        .map(|entry| Caption {
            figures: super::studio::figures(imports, entry, prices),
        });
    // nothing chosen: the window says it once (studio::empty_message)
    let Some(entry) = imports.active.and_then(|id| imports.entries.iter_mut().find(|e| e.id == id)) else {
        return;
    };
    let caption = caption.unwrap_or_default();
    let play_request = imports.play_request;
    // the row whose bind is still running holds no request yet: Stop
    // cancels it all the same
    let binding = imports.play_request.and(imports.play_owner);
    let possible = imports.own_stage_possible;
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("import_preview_inner").max_rect(full));
    match &entry.source {
        Some(Source::Mesh(_)) => {
            // `AURORA_DEMO_IMPORT_BODY` shows another body for a demo
            // capture, the setting left alone (docs/TESTING.md)
            let demo_body = imports
                .demo_started
                .then(|| std::env::var("AURORA_DEMO_IMPORT_BODY").ok())
                .flatten();
            let chosen = match demo_body.as_deref().map(str::trim) {
                Some("own") => MeshBody::Own,
                Some("standard") => MeshBody::Standard,
                Some("skeleton") => MeshBody::Skeleton,
                _ => prefs.mesh_preview_body,
            };
            // `AURORA_DEMO_IMPORT_POSE` the same for the pose
            let demo_pose = imports
                .demo_started
                .then(|| std::env::var("AURORA_DEMO_IMPORT_POSE").ok())
                .flatten();
            let pose = match demo_pose.as_deref().map(str::trim) {
                Some("t") => MeshPose::TPose,
                Some("a") => MeshPose::APose,
                Some("standing") => MeshPose::Standing,
                Some("walking") => MeshPose::Walking,
                Some("running") => MeshPose::Running,
                Some("sitting") => MeshPose::Sitting,
                Some("flying") => MeshPose::Flying,
                _ => prefs.mesh_preview_pose,
            };
            let ao = imports.ao_moves.clone();
            let own = OwnStage {
                stage: &mut imports.own_stage,
                wanted: &mut imports.own_stage_wanted,
                possible,
            };
            let chosen = Chosen { body: chosen, pose, ao };
            mesh_preview(
                &mut child,
                p,
                entry,
                prefs,
                full,
                &mut imports.preview_expanded,
                own,
                chosen,
                actions,
            );
        }
        Some(Source::Texture(_) | Source::Stored(..)) => texture_preview(&mut child, p, entry, prefs, actions, full, &caption),
        Some(Source::Material { .. }) => material_preview(&mut child, p, entry, prefs, full, loading_demo, &caption),
        Some(Source::Sound(source)) => {
            // a card of its own height at the top of the column, not a stage
            sound_panel::preview(&mut child, p, entry.id, source, &mut entry.sound, full, actions);
        }
        Some(Source::Animation { .. }) => {
            let active = entry.player.request.is_some() && entry.player.request == play_request || binding == Some(entry.id);
            let own = OwnStage {
                stage: &mut imports.own_stage,
                wanted: &mut imports.own_stage_wanted,
                possible,
            };
            animation_preview(&mut child, p, entry, prefs, actions, full, &caption, own, active);
        }
        None => {
            child.vertical_centered(|ui| {
                ui.add_space(full.height() * 0.4);
                ui.spinner();
            });
        }
    }
}

/// The caption over the stage's foot, as the AO window's preview has: the
/// item's three figures (the land impact and fee of a mesh once
/// calculated…). It took the place
/// of the summary card (human request, 2026-11-29).
#[derive(Default)]
struct Caption {
    figures: [(String, String, bool); 3],
}

/// The caption's height: the figures alone (the kind and the name are in
/// the queue and in the cards, human request 2026-11-29).
const CAPTION: f32 = 40.0;

fn paint_caption(ui: &egui::Ui, p: &Palette, rect: egui::Rect, top: f32, caption: &Caption) {
    let left = rect.left() + 18.0;
    let (_, light) = ground(ui, p);
    let (ink, muted) = if light {
        (p.bar, p.bar.lerp_to_gamma(p.muted, 0.35))
    } else {
        (p.ink, p.muted)
    };
    let mut x = left;
    for (value, label, quiet) in &caption.figures {
        let value_galley = ui.painter().layout_no_wrap(
            value.clone(),
            egui::FontId::proportional(if *quiet { 12.5 } else { 16.0 }),
            if *quiet { muted } else { ink },
        );
        let label_galley = ui
            .painter()
            .layout_no_wrap(label.to_uppercase(), egui::FontId::proportional(9.5), muted);
        let column = value_galley.size().x.max(label_galley.size().x);
        if x + column > rect.right() - 18.0 {
            break;
        }
        ui.painter()
            .galley(egui::pos2(x, top + 20.0 - value_galley.size().y), value_galley, ink);
        ui.painter().galley(egui::pos2(x, top + 24.0), label_galley, muted);
        x += column + 22.0;
    }
}

/// The tools floating over the top of the stage: `left` (the view switch)
/// at the left, `right` (the icons) at the right; when they do not fit side
/// by side (the preview at its narrowest), the icons go to a second row.
fn top_tools(ui: &mut egui::Ui, rect: egui::Rect, salt: &str, left: impl FnOnce(&mut egui::Ui), right: impl FnOnce(&mut egui::Ui)) -> bool {
    let bar = egui::Rect::from_min_size(rect.min + Vec2::new(INSET, BAR_TOP), Vec2::new(rect.width() - INSET * 2.0, BAR));
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_preview_tools"), bar));
    let wrap_key = egui::Id::unique(("import_tools_wrap", salt));
    let wrap = ui.data(|data| data.get_temp::<bool>(wrap_key)).unwrap_or(false);
    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((salt, "left"))
            .max_rect(bar)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left(&mut left_ui);
    let used = left_ui.min_rect().width();
    let right_bar = if wrap { bar.translate(Vec2::new(0.0, BAR + 4.0)) } else { bar };
    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((salt, "right"))
            .max_rect(right_bar)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right(&mut right_ui);
    let needed = used + right_ui.min_rect().width() + 8.0;
    ui.data_mut(|data| data.insert_temp(wrap_key, needed > bar.width()));
    wrap
}

/// The stage's ground, Inspect's, or its light one (the bar's bulb), and
/// whether it is the light one.
fn ground(ui: &egui::Ui, p: &Palette) -> (egui::Color32, bool) {
    let light = ui
        .data_mut(|data| data.get_persisted::<bool>(egui::Id::unique(LIGHT)))
        .unwrap_or(false);
    let color = if light {
        crate::ui::object_stage::light_ground(p)
    } else {
        crate::ui::object_stage::ground_color(p)
    };
    (color, light)
}

/// Where a caption `height` tall starts over the stage's foot, above its bar.
fn caption_top(rect: egui::Rect, height: f32) -> f32 {
    rect.bottom() - EDGE - STAGE_BAR - if height > 0.0 { height + 8.0 } else { 0.0 }
}

/// The floors of the models alive, each held weakly (its address is never
/// another model's while it lives, and its geometry goes with its last
/// strong holder): the preview worker measures a model's floor as it makes
/// it (`lowest`, `remember_floor`), so switching between rows, however
/// many, never scans their vertices on the frame loop.
type Floors = Vec<(std::sync::Weak<aurora_render::preview::Model>, f32)>;

fn floors_key() -> egui::Id {
    egui::Id::unique("import_stage_floors")
}

/// The lowest point of a model, for the studio's floor: its vertices'
/// lowest height at rest (a skinned mesh as the Weights view poses it), or
/// the foot of its bounds when it has none. Measured on the preview worker.
/// The rig preview does not count: the floor stays under the mesh, framed,
/// as in the other views, whatever part of the body the item covers.
pub(in crate::imports) fn lowest(model: &aurora_render::preview::Model) -> f32 {
    let lowest = model
        .parts
        .iter()
        .filter(|part| part.guide.is_none())
        .flat_map(|part| {
            part.vertices
                .iter()
                .map(move |vertex| super::super::preview::rest_point(part, vertex).z)
        })
        .fold(f32::INFINITY, f32::min);
    if lowest.is_finite() {
        lowest
    } else {
        model.center.z - model.radius
    }
}

/// Keeps `floor` as the floor of `model`, dropping the models freed since.
pub(in crate::imports) fn remember_floor(ctx: &egui::Context, model: &Arc<aurora_render::preview::Model>, floor: f32) {
    ctx.data_mut(|data| {
        let floors = data.get_temp_mut_or_default::<Floors>(floors_key());
        floors.retain(|(kept, _)| kept.strong_count() > 0 && !std::ptr::eq(kept.as_ptr(), Arc::as_ptr(model)));
        floors.push((Arc::downgrade(model), floor));
    });
}

/// A model's floor: the one its worker measured, or measured here once for
/// a model made elsewhere (a saved preview model).
fn floor(ui: &egui::Ui, model: &Arc<aurora_render::preview::Model>) -> f32 {
    let known = ui.data(|data| {
        data.get_temp::<Floors>(floors_key()).and_then(|floors| {
            floors
                .iter()
                .find(|(kept, _)| std::ptr::eq(kept.as_ptr(), Arc::as_ptr(model)) && kept.strong_count() > 0)
                .map(|(_, floor)| *floor)
        })
    });
    known.unwrap_or_else(|| {
        let floor = lowest(model);
        remember_floor(ui.ctx(), model, floor);
        floor
    })
}

/// The 3D stage over `rect`: dragged to turn (right or Shift to move), the
/// wheel to come closer, a double-click back to the start. The model stands
/// between the tools and the caption starting at `caption`, framed by its
/// height and its width, and the picture blurs under the caption's fade.
/// `studio`: lit as in a photo studio standing on its floor; off for the
/// flat diagnostic views of a mesh.
#[allow(clippy::too_many_arguments)]
fn stage(
    ui: &mut egui::Ui,
    p: &Palette,
    salt: impl std::hash::Hash + std::fmt::Debug,
    model: Option<&Arc<aurora_render::preview::Model>>,
    view: &mut aurora_render::preview::View,
    pose: Option<aurora_render::preview::Pose>,
    rect: egui::Rect,
    caption: f32,
    studio: bool,
    own_background: bool,
    icon: &str,
    failed: bool,
) -> egui::Response {
    let (ground, _) = ground(ui, p);
    ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, ground);
    let id = ui.scope_id().with(salt);
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    let Some(model) = model else {
        super::studio::paint_icon(
            ui,
            icon,
            egui::Rect::from_center_size(rect.center(), Vec2::splat(48.0)),
            p.muted_dim,
        );
        // a spinner only while it is being made: a preview that failed
        // shows its error elsewhere, and nothing turns
        if !failed {
            ui.put(
                egui::Rect::from_center_size(rect.center() + Vec2::new(0.0, 48.0), Vec2::splat(20.0)),
                egui::Spinner::new(),
            );
        }
        return response;
    };
    let moving = response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
        || (response.dragged_by(egui::PointerButton::Primary) && ui.input(|i| i.modifiers.shift));
    // the middle-drag pans: not the auto-scroll of Preferences ›
    // Accessibility › Scrolling in a list around the preview, from the press
    crate::ui::scroll_area::claim_middle(ui, &response);
    if response.dragged() {
        let delta = ui.input(|i| i.pointer.delta());
        if moving {
            view.pan[0] += delta.x / rect.width();
            view.pan[1] += delta.y / rect.height();
        } else {
            view.yaw -= delta.x * 0.01;
            view.pitch = (view.pitch + delta.y * 0.01).clamp(-1.5, 1.5);
        }
    }
    if response.hovered() {
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0.0 {
            ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
            view.distance = (view.distance * (-wheel * 0.002).exp()).clamp(0.2, 20.0);
        }
    }
    if response.double_clicked() {
        view.reset_camera();
    }
    stage_keys(ui, &response, view);
    // framed in the room between the tools and the caption, as the stage
    // frames what it shows (object_stage's view)
    let free = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.top() + TOOLS_ROOM),
        egui::pos2(rect.right(), (caption - 8.0).max(rect.top() + TOOLS_ROOM + 40.0)),
    );
    let mut shown = *view;
    shown.distance *= (rect.height() / free.height().max(1.0)).max(rect.height() / free.width().max(1.0));
    let middle = (free.center() - rect.center()) / rect.size().max(Vec2::splat(1.0));
    shown.pan = [view.pan[0] + middle.x, view.pan[1] + middle.y];
    if !own_background {
        shown.background = ground.to_normalized_gamma_f32();
    }
    shown.studio = studio.then(|| aurora_render::preview::Studio {
        floor: Some(floor(ui, model)),
    });
    let veil = veil(rect, caption);
    aurora_render::preview::paint_stage_veiled(ui, id.with("picture"), model.clone(), shown, rect, pose, None, Some(veil));
    response
}

/// The picture's veil: blurred toward the foot from above the caption.
fn veil(rect: egui::Rect, caption: f32) -> aurora_render::preview::Veil {
    aurora_render::preview::Veil {
        from: (caption - FADE - rect.top()) / rect.height().max(1.0),
        depth: VEIL_DEPTH,
    }
}

/// The fade to the ground from above the caption to the foot, under the
/// caption and the bar (the AO window's preview's).
fn foot(ui: &egui::Ui, p: &Palette, rect: egui::Rect, caption: f32) {
    let (ground, _) = ground(ui, p);
    let area = egui::Rect::from_min_max(egui::pos2(rect.left(), caption - FADE), rect.max);
    let clear = ground.gamma_multiply(0.0);
    let solid = ground.gamma_multiply(0.92);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(area.left_top(), clear);
    mesh.colored_vertex(area.right_top(), clear);
    mesh.colored_vertex(area.right_bottom(), solid);
    mesh.colored_vertex(area.left_bottom(), solid);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// The stage's bar of buttons at the foot: turn, look from higher or lower,
/// closer or further, back to the start, and the ground's bulb; its hint at
/// the right when there is room. The buttons are Inspect's. `switch`: with
/// the ground's sun or moon, which a mesh's preview has above.
fn stage_bar(ui: &mut egui::Ui, p: &Palette, rect: egui::Rect, view: &mut aurora_render::preview::View, switch: bool) {
    use crate::ui::object_stage::tool;
    let (_, light) = ground(ui, p);
    let bar = egui::Rect::from_min_max(
        egui::pos2(rect.left() + EDGE, rect.bottom() - EDGE - STAGE_BAR),
        egui::pos2(rect.right() - EDGE, rect.bottom() - EDGE),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("import_stage_bar")
            .max_rect(bar.shrink2(Vec2::new(4.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 2.0;
    // on the light ground the buttons are dark, as the stage's
    let dark = light;
    // the camera's own buttons only with Preferences › Accessibility ›
    // Camera buttons under previews: the pointer and the keys turn it
    if crate::ui::object_stage::camera_buttons() {
        if tool(ui, p, dark, "rotate", aurora_i18n::tr!("stage-turn-left")) {
            view.yaw += 0.5;
        }
        if tool(ui, p, dark, "rotate-clockwise", aurora_i18n::tr!("stage-turn-right")) {
            view.yaw -= 0.5;
        }
        if tool(ui, p, dark, "arrow-up", aurora_i18n::tr!("stage-higher")) {
            view.pitch = (view.pitch + 0.25).min(1.4);
        }
        if tool(ui, p, dark, "arrow-down", aurora_i18n::tr!("stage-lower")) {
            view.pitch = (view.pitch - 0.25).max(-1.2);
        }
        if tool(ui, p, dark, "plus", aurora_i18n::tr!("stage-nearer")) {
            view.distance = (view.distance * 0.8).max(0.2);
        }
        if tool(ui, p, dark, "minus", aurora_i18n::tr!("stage-further")) {
            view.distance = (view.distance * 1.25).min(20.0);
        }
    }
    if switch && crate::ui::object_stage::ground_switch(ui, p, light) {
        ui.data_mut(|data| data.insert_persisted(egui::Id::unique(LIGHT), !light));
    }
    let font = egui::FontId::proportional(11.0);
    let muted = if light { p.bar.lerp_to_gamma(p.muted, 0.25) } else { p.muted };
    if let Some((hint, width)) = crate::ui::object_stage::fitting_hint(ui, &font) {
        widgets::paint_elided(
            ui,
            hint,
            egui::pos2(bar.right() - 8.0 - width, bar.center().y),
            width + 1.0,
            font,
            muted,
        );
    }
}

// ---------------------------------------------------------------- texture --

/// A texture: on its own (as uploaded, tiled, or its alpha channel) over a
/// checkerboard, or worn by one of the Second Life viewer's preview bodies
/// (LLPreviewTexture's and LLFloaterImagePreview's "Preview image as").
fn texture_preview(
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &mut Entry,
    prefs: &mut Preferences,
    actions: &mut Vec<Action>,
    rect: egui::Rect,
    words: &Caption,
) {
    let id = entry.id;
    let old_target = entry.texture_target;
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
    let worn = entry.texture_target != 0;
    if worn {
        apply_preview_colors(&mut entry.view, p, prefs);
        let caption = caption_top(rect, CAPTION);
        let failed = entry.preview_error.is_some() && !entry.preview_pending;
        // the model is the body part the texture was last shown on: kept
        // while the next part's job runs, but a failed job does not show
        // the previous part as its result (the stage says nothing turns)
        let response = stage(
            ui,
            p,
            ("texture_preview", id),
            entry.model.as_ref().filter(|_| !failed),
            &mut entry.view,
            None,
            rect,
            caption,
            true,
            prefs.preview_background.is_some(),
            "photo-filled",
            failed,
        );
        widgets::local_texture::paint(ui, p, response.rect);
        foot(ui, p, rect, caption);
        paint_caption(ui, p, rect, caption, words);
    } else {
        flat_texture(ui, p, entry, rect);
        // no stage bar under a flat picture: the caption at the foot
        let caption = rect.bottom() - 14.0 - CAPTION;
        foot(ui, p, rect, caption);
        paint_caption(ui, p, rect, caption, words);
    }
    top_tools(
        ui,
        rect,
        "import_texture_tools",
        |ui| {
            if !worn {
                let alpha_missing = entry.preview_alpha.is_none().then_some(aurora_i18n::tr!("import-view-alpha-none"));
                let views = [
                    (aurora_i18n::tr!("import-view-as-uploaded"), false),
                    (aurora_i18n::tr!("import-view-tiled"), false),
                    (aurora_i18n::tr!("import-view-alpha"), false),
                ];
                if alpha_missing.is_some() && entry.texture_view == 2 {
                    entry.texture_view = 0;
                }
                widgets::segmented_with_disabled(ui, p, &mut entry.texture_view, &views, &[None, None, alpha_missing]);
            }
        },
        |ui| {
            if entry.texture_target != 0 {
                preview_colors_button(ui, p, id, prefs);
            }
            if widgets::icon_button(ui, p, "refresh", aurora_i18n::tr!("import-preview-reset-view"), true) {
                entry.view.reset_camera();
            }
            let before = entry.texture_target;
            egui::ComboBox::from_id_salt(("import_texture_target", id))
                .width(150.0)
                .selected_text(labels[entry.texture_target.min(9)])
                .show_choices(ui, |ui| {
                    crate::ui::menu::over_window(ui);
                    for (index, label) in labels.into_iter().enumerate() {
                        list_selection(ui, &mut entry.texture_target, index, label);
                    }
                })
                .response
                .on_hover_text(aurora_i18n::tr!("import-view-shown-on"));
            // the flat picture moves in points, the 3D stage in parts of
            // its view: from one to the other the camera starts again
            if (before == 0) != (entry.texture_target == 0) {
                entry.view.reset_camera();
            }
        },
    );
    if worn {
        stage_bar(ui, p, rect, &mut entry.view, true);
    }
    if old_target != entry.texture_target {
        entry.preview_generation += 1;
        actions.push(Action::Preview(id));
    }
}

/// The picture alone, as uploaded, tiled three by three, or its alpha.
fn flat_texture(ui: &mut egui::Ui, p: &Palette, entry: &mut Entry, canvas: egui::Rect) {
    let id = entry.id;
    let response = ui.interact(
        canvas,
        ui.scope_id().with(("import_texture_canvas", id)),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter().with_clip_rect(canvas);
    painter.rect_filled(canvas, egui::CornerRadius::ZERO, ground(ui, p).0);
    let picture = if entry.texture_view == 2 {
        &entry.preview_alpha
    } else {
        &entry.preview
    };
    let Some(texture) = picture else {
        if entry.preview_pending {
            ui.put(
                egui::Rect::from_center_size(canvas.center(), Vec2::splat(24.0)),
                egui::Spinner::new(),
            );
        }
        return;
    };
    let view = &mut entry.view;
    if response.dragged() {
        let delta = response.drag_delta();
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
        view.reset_camera();
    }
    let tiles = if entry.texture_view == 1 { 3.0 } else { 1.0 };
    let size = texture.size_vec2();
    // fit the whole (tiled) picture, then the wheel zooms around it
    let fit = ((canvas.width() - 48.0) / (size.x * tiles)).min((canvas.height() - 120.0) / (size.y * tiles));
    let scale = fit * 3.0 / view.distance;
    let tile = size * scale;
    let whole = egui::Rect::from_center_size(canvas.center() + Vec2::from(view.pan), tile * tiles);
    if entry.texture_view != 2 {
        // the checkerboard only under the picture, so its edges read
        let checker = whole.intersect(canvas);
        let first = ((checker.min - whole.min) / CHECKER).floor();
        let mut y = whole.top() + first.y * CHECKER;
        let mut row = first.y as i32;
        while y < checker.bottom() {
            let mut x = whole.left() + first.x * CHECKER;
            let mut column = first.x as i32;
            while x < checker.right() {
                let cell = egui::Rect::from_min_size(egui::pos2(x, y), Vec2::splat(CHECKER)).intersect(checker);
                painter.rect_filled(cell, 0.0, if (row + column) % 2 == 0 { p.field } else { p.raised });
                x += CHECKER;
                column += 1;
            }
            y += CHECKER;
            row += 1;
        }
    }
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    for row in 0..tiles as i32 {
        for column in 0..tiles as i32 {
            let at = whole.min + Vec2::new(column as f32 * tile.x, row as f32 * tile.y);
            painter.image(texture.id(), egui::Rect::from_min_size(at, tile), uv, widgets::PICTURE_TINT);
        }
    }
    widgets::local_texture::paint(ui, p, canvas);
}

// --------------------------------------------------------------- material --

/// A material on one of the preview shapes, lit like the world.
fn material_preview(
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &mut Entry,
    prefs: &mut Preferences,
    rect: egui::Rect,
    loading_demo: bool,
    words: &Caption,
) {
    let id = entry.id;
    let Some(Source::Material { value, .. }) = &entry.source else {
        return;
    };
    entry.view.material = Some(super::super::preview::material(value));
    apply_preview_colors(&mut entry.view, p, prefs);
    let old_shape = entry.material_shape;
    let caption = caption_top(rect, CAPTION);
    let model = entry.model.as_ref().filter(|_| !loading_demo);
    let failed = entry.preview_error.is_some() && !entry.preview_pending;
    let response = stage(
        ui,
        p,
        ("material_preview", id),
        model,
        &mut entry.view,
        None,
        rect,
        caption,
        true,
        prefs.preview_background.is_some(),
        "cube-3d-sphere",
        failed,
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("material_canvas", id)), response.rect));
    widgets::local_texture::paint(ui, p, response.rect);
    foot(ui, p, rect, caption);
    paint_caption(ui, p, rect, caption, words);
    top_tools(
        ui,
        rect,
        "import_material_tools",
        |ui| {
            let shapes = super::super::preview::MaterialShape::ALL;
            let mut index = shapes.iter().position(|shape| *shape == entry.material_shape).unwrap_or(0);
            let labels: Vec<(&str, bool)> = shapes.iter().map(|shape| (shape.label(), false)).collect();
            if widgets::segmented(ui, p, &mut index, &labels) {
                entry.material_shape = shapes[index];
            }
        },
        |ui| {
            preview_colors_button(ui, p, id, prefs);
        },
    );
    stage_bar(ui, p, rect, &mut entry.view, true);
    if old_shape != entry.material_shape {
        entry.preview_generation += 1;
        entry.model = None;
        entry.preview_error = None;
    }
}

// -------------------------------------------------------------- animation --

/// What the Weights view of a rigged mesh shows, as chosen (or a demo
/// capture's): the body, its pose, and our AO's moves.
struct Chosen {
    body: MeshBody,
    pose: MeshPose,
    ao: AoMoves,
}

/// The animation preview's stage of our own outfit (`Imports::own_stage`),
/// and where the column says it drew it.
struct OwnStage<'a> {
    stage: &'a mut crate::ui::object_stage::StageUi,
    wanted: &'a mut Option<Uuid>,
    possible: bool,
}

/// An animation played on the preview model (our own avatar by default, in
/// what it wears; Standard or a saved model), over one of the base poses,
/// with the model's menu and the base poses above it and the player under it
/// (`animation_controls`, human design 2026-12-05).
#[allow(clippy::too_many_arguments)]
fn animation_preview(
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &mut Entry,
    prefs: &mut Preferences,
    actions: &mut Vec<Action>,
    rect: egui::Rect,
    words: &Caption,
    own: OwnStage,
    active: bool,
) {
    let id = entry.id;
    let Some(Source::Animation { animation, bvh, .. }) = &entry.source else {
        return;
    };
    let frame = bvh.as_ref().map(|bvh| bvh.frame_time);
    apply_preview_colors(&mut entry.view, p, prefs);
    // the player is the caption's foot
    let transport = super::animation_controls::TRANSPORT;
    let caption = caption_top(rect, CAPTION + 8.0 + transport);
    // our own avatar while it is in the world (Standard stands in for it
    // otherwise): the AO preview's stage, posed by the import copy the app
    // keeps while this frame asks for it
    let own_avatar = prefs.animation_own_avatar && own.possible;
    let mut own_drawn = false;
    if own_avatar {
        *own.wanted = Some(id);
        let (ground, light) = ground(ui, p);
        if own.stage.stage.shows(None) {
            ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, ground);
            own.stage.light = light;
            own.stage.ground_in_bar = true;
            own.stage.veil = Some(veil(rect, caption));
            own.stage.keep_bottom = rect.bottom() - caption + 8.0 - STAGE_BAR - EDGE;
            let spoken = aurora_i18n::tr!("import-animation-model-own");
            let _ = own.stage.show(ui, p, rect, TOOLS_ROOM, Default::default(), spoken, &|_| None);
            own_drawn = true;
        } else {
            // the copy and its outfit being made turn the spinner; a stage
            // that came back with nothing to draw (or that RLVa hides) shows
            // its icon alone, as a failed preview does
            let waiting = matches!(own.stage.stage.model(), Ok(_) | Err(crate::object_stage::Absent::Loading));
            stage(
                ui,
                p,
                ("animation_preview", id),
                None,
                &mut entry.view,
                None,
                rect,
                caption,
                true,
                false,
                "user",
                !waiting,
            );
        }
    } else {
        let failed = entry.preview_error.is_some() && !entry.preview_pending;
        let response = stage(
            ui,
            p,
            ("animation_preview", id),
            entry.model.as_ref(),
            &mut entry.view,
            entry.player.pose.clone(),
            rect,
            caption,
            true,
            prefs.preview_background.is_some(),
            "run",
            failed,
        );
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("animation_canvas", id)), response.rect));
    }
    foot(ui, p, rect, caption);
    paint_caption(ui, p, rect, caption, words);
    let timeline = caption + CAPTION + 8.0;
    let bar = egui::Rect::from_min_max(
        egui::pos2(rect.left() + INSET, timeline),
        egui::pos2(rect.right() - INSET, timeline + transport),
    );
    let mut bar_ui = ui.new_child(egui::UiBuilder::new().id_salt("import_animation_transport").max_rect(bar));
    // (a media player's bar over the picture, on either ground)
    let face = p.field.gamma_multiply(0.86);
    let timed = super::animation_controls::transport(
        &mut bar_ui,
        p,
        id,
        &mut entry.player,
        animation,
        frame,
        active,
        prefs,
        false,
        face,
        actions,
    );
    // (both sides take the preferences, one after the other)
    let shared = std::cell::RefCell::new(&mut *prefs);
    top_tools(
        ui,
        rect,
        "import_animation_tools",
        |ui| {
            let prefs = &mut **shared.borrow_mut();
            super::animation_controls::model_menu(ui, p, id, prefs, &entry.animation_model, own.possible, false, actions);
            ui.add_space(4.0);
            // the base pose only plays under the preview: it is not uploaded
            // (room kept for the colours button on the right)
            let reserve = if own_drawn { 0.0 } else { 40.0 };
            super::animation_controls::bases(ui, p, &mut entry.player, animation, reserve);
        },
        |ui| {
            // (our own stage keeps Inspect's grounds: the colours are the
            // preview model's)
            if !own_drawn {
                preview_colors_button(ui, p, id, &mut shared.borrow_mut());
            }
        },
    );
    if own_drawn {
        let before = own.stage.light;
        own.stage.show_bar(ui, p, rect);
        if own.stage.light != before {
            ui.data_mut(|data| data.insert_persisted(egui::Id::unique(LIGHT), own.stage.light));
        }
    } else {
        stage_bar(ui, p, rect, &mut entry.view, true);
    }
    if let Some(timing) = timed {
        super::animation_controls::apply_timing(entry, timing, actions);
    }
}

// ------------------------------------------------------------------- mesh --

/// A mesh's preview: how it is drawn (shaded, its wireframe, its physics,
/// its skin weights) and the preview tools above, the model in the middle,
/// and its four levels under it, each with the triangles it keeps.
#[allow(clippy::too_many_arguments)]
fn mesh_preview(
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &mut Entry,
    prefs: &mut Preferences,
    rect: egui::Rect,
    expanded: &mut bool,
    own: OwnStage,
    chosen: Chosen,
    actions: &mut Vec<Action>,
) {
    let id = entry.id;
    // the animation the body plays, as the pose menu chose it
    let motion = chosen.pose.animations(&chosen.ao);
    if let Some(Source::Mesh(draft)) = &mut entry.source {
        draft.preview_motion = motion;
    }
    let (chosen, pose, ao) = (chosen.body, chosen.pose, chosen.ao);
    // our own avatar wears it: Inspect's stage of our outfit, posed by the
    // import copy, with the mesh among what it wears (`App::import_own_stage`)
    let wants_own = chosen == MeshBody::Own
        && own.possible
        && matches!(&entry.source, Some(Source::Mesh(draft))
            if draft.inspector.avatar.valid() && draft.options.skin && draft.preview_weights && !draft.preview_physics);
    if wants_own {
        // (asked while the standard body stands in for a stage RLVa
        // refuses: the copy stays, and with it the answer)
        *own.wanted = Some(id);
    }
    // where our outfit cannot be shown (RLVa, nothing to show), the
    // standard body stands in for it, as out of the world
    let shut = matches!(
        own.stage.stage.model(),
        Err(crate::object_stage::Absent::Refused | crate::object_stage::Absent::Nothing)
    );
    let body = match chosen {
        MeshBody::Own if !own.possible || (wants_own && shut) => MeshBody::Standard,
        body => body,
    };
    if let Some(Source::Mesh(draft)) = &mut entry.source
        && draft.preview_body != body
    {
        // (only the standard body changes what the preview is made of)
        let remade = draft.preview_body == MeshBody::Standard || body == MeshBody::Standard;
        draft.preview_body = body;
        if remade {
            entry.invalidate_preview();
        }
    }
    let Some(Source::Mesh(draft)) = &entry.source else { return };
    let rigged = draft.inspector.avatar.valid() && draft.options.skin;
    let failed = entry.preview_error.is_some() && !entry.preview_pending;
    // (a preview that could not be made says so on its own stage)
    let on_own = wants_own && body == MeshBody::Own && !failed;
    let before = (entry.view.edges, draft.preview_physics, draft.preview_weights, draft.preview_lod);
    // the studio's light in every view, so that switching views changes
    // what is shown, never the light; but a see-through collision fill is
    // composited after the outlines in the studio, which would hide the
    // degenerate triangles' warning lines under it: that one stays flat
    let studio = !(draft.preview_physics && prefs.preview_physics_fill.is_some_and(|fill| fill[3] < 1.0));
    let mut mode = if draft.preview_weights && rigged {
        3
    } else if draft.preview_physics {
        2
    } else {
        usize::from(entry.view.edges)
    };
    let mut switched = false;
    // the levels alone at the stage's foot: no figures over them (the fee
    // and the land impact are in the settings and the footer) nor a bar of
    // camera buttons under them: the pointer turns the view, and the arrow
    // keys once it has the focus (human request, 2026-12-21)
    let strip = 44.0;
    // Preferences › Accessibility › Camera buttons under previews: the
    // camera's bar at the foot, the levels over it
    let buttons = crate::ui::object_stage::camera_buttons();
    let under = if buttons { EDGE + STAGE_BAR + 6.0 } else { INSET };
    let caption = rect.bottom() - under - strip - 8.0;
    mesh_panel::prepare_view(entry, p, prefs);
    let mut own_drawn = false;
    if on_own {
        let (ground, light) = ground(ui, p);
        if own.stage.stage.shows(Some(id)) {
            ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, ground);
            own.stage.light = light;
            // (its switch is with the tools above)
            own.stage.ground_in_bar = false;
            own.stage.veil = Some(veil(rect, caption));
            own.stage.keep_bottom = rect.bottom() - caption + 8.0 - STAGE_BAR - EDGE;
            let spoken = aurora_i18n::tr!("import-animation-model-own");
            let _ = own
                .stage
                .show(ui, p, rect, TOOLS_ROOM + MODEL_ROW, Default::default(), spoken, &|_| None);
            own_drawn = true;
        } else {
            // our copy and its outfit being made turn the spinner
            let waiting = matches!(own.stage.stage.model(), Ok(_) | Err(crate::object_stage::Absent::Loading));
            stage(
                ui,
                p,
                ("mesh_preview", id),
                None,
                &mut entry.view,
                None,
                rect,
                caption,
                true,
                false,
                "user",
                !waiting,
            );
        }
    } else {
        stage(
            ui,
            p,
            ("mesh_preview", id),
            entry.model.as_ref(),
            &mut entry.view,
            entry.mesh_player.pose.clone(),
            rect,
            caption,
            studio,
            prefs.preview_background.is_some(),
            "cube-3d-sphere",
            failed,
        );
    }
    // the view rebuilt alone; while the shape is made, "Checked for you"
    // says so (one spinner per job)
    if (entry.preview_pending || entry.preview_not_before.is_some()) && !super::type_cards::shaping(entry) {
        ui.put(
            egui::Rect::from_min_size(egui::pos2(rect.right() - 30.0, rect.top() + TOOLS_ROOM), Vec2::splat(14.0)),
            egui::Spinner::new().size(14.0),
        );
    }
    foot(ui, p, rect, caption);
    let colors_at = egui::pos2(rect.right() - INSET - 60.0, rect.top() + BAR_TOP);
    let mut reset = false;
    let two_rows = top_tools(
        ui,
        rect,
        "import_mesh_tools",
        |ui| {
            let views = [
                (aurora_i18n::tr!("import-view-shaded"), false),
                (aurora_i18n::tr!("import-view-wireframe"), false),
                (aurora_i18n::tr!("import-view-physics"), false),
                (aurora_i18n::tr!("import-view-weights"), false),
            ];
            let unrigged = (!rigged).then_some(aurora_i18n::tr!("import-view-weights-unrigged"));
            if widgets::segmented_size(ui, &views).x <= ui.available_width() {
                switched = widgets::segmented_with_disabled(ui, p, &mut mode, &views, &[None, None, None, unrigged]);
            } else {
                // a narrow preview (human request, 2026-12-04): the four
                // views in a menu under the one shown
                let chevron = crate::ui::icons::global("chevron-down")
                    .map(|t| egui::Image::from_texture(egui::load::SizedTexture::new(t.id(), Vec2::splat(12.0))).tint(p.muted));
                let label = views[mode.min(3)].0;
                let button = match chevron {
                    Some(image) => egui::Button::image_and_text(image, label),
                    None => egui::Button::new(label),
                };
                crate::ui::menu::button(ui, p, button, |ui| {
                    crate::ui::menu::over_window(ui);
                    for (index, (name, _)) in views.iter().enumerate() {
                        let enabled = index != 3 || rigged;
                        if crate::ui::menu::check(ui, p, "", name, mode == index, enabled) {
                            switched = mode != index;
                            mode = index;
                        }
                    }
                });
            }
        },
        |ui| {
            // three bare icons in the ground's opposite colour (human
            // request, 2026-12-21): expand; the options, which keep the
            // colours and the view's reset; the ground's sun or moon, as
            // the AO window's
            let (_, light) = ground(ui, p);
            let (icon, tip) = if *expanded {
                ("arrows-minimize", aurora_i18n::tr!("import-preview-collapse"))
            } else {
                ("arrows-maximize", aurora_i18n::tr!("import-preview-expand"))
            };
            if crate::ui::object_stage::ground_tool(ui, p, light, icon, tip) {
                *expanded = !*expanded;
            }
            ui.add_space(2.0);
            let start = aurora_render::preview::View::default();
            let moved = if own_drawn {
                own.stage.camera_moved()
            } else {
                (entry.view.yaw, entry.view.pitch, entry.view.distance, entry.view.pan)
                    != (start.yaw, start.pitch, start.distance, start.pan)
            };
            crate::ui::object_stage::ground_menu(ui, p, light, "settings-filled", aurora_i18n::tr!("import-preview-settings"), |ui| {
                // (over the stage, which is opaque: the menus' own glass would
                // show the world as if through a hole in the window; so do
                // the other menus of this column)
                crate::ui::menu::over_window(ui);
                ui.set_min_width(230.0);
                // the view switch beside it already shows the edges, the
                // collision shape and the weights
                mesh_panel::preview_controls(ui, p, entry, false, own_drawn);
                crate::ui::menu::separator(ui, p);
                // (our own stage keeps Inspect's grounds: the colours are the
                // preview model's)
                if !own_drawn && crate::ui::menu::item(ui, p, "palette-filled", aurora_i18n::tr!("import-preview-colors")) {
                    super::toggle_preview_colors(ui.ctx(), id);
                }
                // (a double-click on the stage does the same)
                if crate::ui::menu::check(ui, p, "restore", aurora_i18n::tr!("stage-reset"), false, moved) {
                    reset = true;
                }
            });
            ui.add_space(2.0);
            if crate::ui::object_stage::ground_switch(ui, p, light) {
                ui.data_mut(|data| data.insert_persisted(egui::Id::unique(LIGHT), !light));
            }
        },
    );
    super::preview_colors_window(ui, p, id, prefs, colors_at);
    if reset {
        entry.view.reset_camera();
        if own_drawn {
            own.stage.reset_camera();
        }
    }
    if buttons {
        if own_drawn {
            own.stage.show_bar(ui, p, rect);
        } else if entry.model.is_some() {
            stage_bar(ui, p, rect, &mut entry.view, false);
        }
    }
    // what wears it, under the views, while the Weights view poses it
    if rigged && mode == 3 {
        // (under the icons too where a narrow column puts them on a second
        // row; the two menus one over the other where they do not fit)
        let top = BAR_TOP + BAR + 8.0 + if two_rows { BAR + 4.0 } else { 0.0 };
        let at = egui::Rect::from_min_size(rect.min + Vec2::new(INSET, top), Vec2::new(rect.width() - INSET * 2.0, BAR));
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("import_mesh_body")
                .max_rect(at)
                .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true)),
        );
        row.spacing_mut().item_spacing = Vec2::splat(6.0);
        body_menu(&mut row, p, prefs, chosen, own.possible);
        if pose_menu(&mut row, p, prefs, pose, &ao) {
            actions.push(Action::OpenAo);
        }
    }
    if switched {
        entry.view.edges = mode == 1;
    }
    let Some(Source::Mesh(draft)) = &mut entry.source else { return };
    if switched {
        draft.preview_physics = mode == 2;
        draft.preview_weights = mode == 3;
    }
    let after = (entry.view.edges, draft.preview_physics, draft.preview_weights, draft.preview_lod);
    // the levels, High first, the one shown on the pill: as wide as the
    // column, centred at most `LEVELS_WIDE` wide once it is wider (the
    // preview expanded)
    let levels = caption + 8.0;
    let wide = (rect.width() - INSET * 2.0).min(LEVELS_WIDE);
    let bar = egui::Rect::from_min_size(egui::pos2(rect.center().x - wide / 2.0, levels), Vec2::new(wide, strip));
    let radius = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(bar, radius, p.field.gamma_multiply(0.92));
    let inner = bar.shrink(2.0);
    let width = inner.width() / 4.0;
    let slot = 3 - draft.preview_lod.min(3);
    // no slide with Reduce animations (`theme::apply_motion` sets the
    // style's animation time to zero)
    let slide = if ui.style().animation_time <= 0.0 { 0.0 } else { 0.18 };
    let x = ui
        .ctx()
        .animate_value_with_time(ui.scope_id().with("import_lod_pill"), slot as f32, slide);
    ui.painter().rect_filled(
        egui::Rect::from_min_size(egui::pos2(inner.left() + x * width, inner.top()), Vec2::new(width, inner.height())),
        radius,
        p.raised,
    );
    let triangles: usize = draft.scene.models.iter().map(|m| m.triangles()).sum();
    for index in 0..4 {
        let level = 3 - index;
        let cell = egui::Rect::from_min_size(
            egui::pos2(inner.left() + index as f32 * width, inner.top()),
            Vec2::new(width, inner.height()),
        );
        let response = ui
            .interact(cell, ui.scope_id().with(("import_lod_strip", level)), egui::Sense::click())
            .on_hover_text(aurora_i18n::tr!("import-lod-preview-help"));
        let on = level == draft.preview_lod;
        ui.painter().text(
            egui::pos2(cell.center().x, cell.top() + 13.0),
            egui::Align2::CENTER_CENTER,
            lod_label(level),
            egui::FontId::proportional(12.0),
            if on || response.hovered() { p.ink } else { p.muted },
        );
        let count =
            mesh_panel::level_triangles(draft, level, triangles).map_or_else(|| "—".to_owned(), |n| aurora_i18n::number(n as f64, 0));
        ui.painter().text(
            egui::pos2(cell.center().x, cell.bottom() - 11.0),
            egui::Align2::CENTER_CENTER,
            count,
            egui::FontId::proportional(11.0),
            if on { p.violet_light } else { p.muted },
        );
        if response.clicked() {
            draft.preview_lod = level;
        }
    }
    let changed_view = after != before || draft.preview_lod != after.3;
    if changed_view && (after.1 != before.1 || after.2 != before.2 || draft.preview_lod != before.3) {
        entry.invalidate_preview();
    }
}

/// The arrow keys turn the view once it has the focus (Shift: they move
/// it), + and - bring it nearer and further, as the camera buttons it lost
/// did and as the object stage's keys do (ui/object_stage.rs).
fn stage_keys(ui: &egui::Ui, response: &egui::Response, view: &mut aurora_render::preview::View) {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, aurora_i18n::tr!("stage-hint")));
    if !response.has_focus() {
        return;
    }
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            response.id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
    let shift = ui.input(|i| i.modifiers.shift);
    let pressed = |key| ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, key) || i.consume_key(egui::Modifiers::NONE, key));
    let [left, right, up, down, nearer, further] = [
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::Plus,
        egui::Key::Minus,
    ]
    .map(|key| f32::from(u8::from(pressed(key))));
    if shift {
        view.pan[0] += (right - left) * 0.06;
        view.pan[1] += (down - up) * 0.06;
    } else {
        view.yaw += (left - right) * 0.5;
        // (the drag's own limits: a focused view is not turned back)
        view.pitch = (view.pitch + (up - down) * 0.25).clamp(-1.5, 1.5);
    }
    view.distance = (view.distance * 0.8f32.powf(nearer - further)).clamp(0.2, 20.0);
}

/// The pose menu of a rigged mesh's Weights view: the still T-pose and
/// A-pose, then the moves our AO has an animation for (its pill says so).
/// For those it has none for, a line says which, and a row opens the AO
/// window: true when it was clicked.
fn pose_menu(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences, chosen: MeshPose, ao: &AoMoves) -> bool {
    let chosen = chosen.shown(ao);
    let mut open_ao = false;
    let name = |pose: MeshPose| -> String {
        match pose.state() {
            Some(state) => state.label().to_owned(),
            None if pose == MeshPose::TPose => aurora_i18n::tr!("import-mesh-pose-t").to_owned(),
            None => aurora_i18n::tr!("import-mesh-pose-a").to_owned(),
        }
    };
    let icon = |pose: MeshPose| match pose {
        MeshPose::TPose => "letter-t",
        MeshPose::APose => "letter-a",
        MeshPose::Standing => "man-filled",
        MeshPose::Walking => "walk",
        MeshPose::Running => "run",
        MeshPose::Sitting => "armchair",
        MeshPose::Flying => "plane-filled",
    };
    let shown = if chosen.state().is_some() {
        aurora_i18n::tr!("import-mesh-pose-from-ao", pose = name(chosen)).to_owned()
    } else {
        name(chosen)
    };
    let response = super::animation_controls::menu_pill(
        ui,
        p,
        aurora_i18n::tr!("import-mesh-pose"),
        icon(chosen),
        shown,
        p.ink,
        false,
        false,
    );
    let rect = response.rect;
    let response = response.on_hover_text(aurora_i18n::tr!("import-mesh-pose-help"));
    crate::ui::menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        crate::ui::menu::over_window(ui);
        ui.set_min_width(rect.width().max(200.0));
        let mut choice = |ui: &mut egui::Ui, pose: MeshPose| {
            if crate::ui::menu::check(ui, p, icon(pose), &name(pose), chosen == pose, true) {
                prefs.mesh_preview_pose = pose;
            }
        };
        choice(ui, MeshPose::TPose);
        choice(ui, MeshPose::APose);
        crate::ui::menu::separator(ui, p);
        let (usable, missing): (Vec<_>, Vec<_>) = MeshPose::ALL
            .into_iter()
            .filter(|pose| pose.state().is_some())
            .partition(|pose| pose.usable(ao));
        if !usable.is_empty() {
            crate::ui::menu::heading(ui, p, aurora_i18n::tr!("import-mesh-pose-ao"));
        }
        for pose in &usable {
            choice(ui, *pose);
        }
        if missing.is_empty() {
            return;
        }
        let missing: Vec<String> = missing.into_iter().map(name).collect();
        let line = match ao.folders {
            AoFolders::Loading => aurora_i18n::tr!("ao-loading").to_owned(),
            AoFolders::Failed => aurora_i18n::tr!("ao-fetch-failed").to_owned(),
            AoFolders::Read if usable.is_empty() => aurora_i18n::tr!("import-mesh-pose-ao-none").to_owned(),
            AoFolders::Read => aurora_i18n::tr!("import-mesh-pose-ao-missing", poses = missing.join(", ")).to_owned(),
        };
        if !usable.is_empty() {
            crate::ui::menu::separator(ui, p);
        }
        crate::ui::menu::heading(ui, p, aurora_i18n::tr!("import-mesh-pose-ao-more"));
        crate::ui::menu::info(ui, p, "info-circle-filled", &line);
        if ao.folders != AoFolders::Loading && crate::ui::menu::item(ui, p, "settings-filled", aurora_i18n::tr!("import-mesh-pose-ao-open"))
        {
            open_ao = true;
        }
    });
    open_ao
}

/// The menu of what wears a rigged mesh in the Weights view: our own
/// avatar, the standard body or the skeleton alone (human request,
/// 2026-12-21). `possible`: our avatar is in the world (else Standard
/// stands in for it, and the menu's tip says so).
fn body_menu(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences, chosen: MeshBody, possible: bool) {
    let choices = [
        (MeshBody::Own, "user-filled", aurora_i18n::tr!("import-animation-model-own")),
        (MeshBody::Standard, "man-filled", aurora_i18n::tr!("import-animation-model-default")),
        (MeshBody::Skeleton, "bone-filled", aurora_i18n::tr!("import-mesh-model-skeleton")),
    ];
    let (_, icon, name) = choices.iter().find(|(body, ..)| *body == chosen).copied().unwrap_or(choices[0]);
    let response = super::animation_controls::menu_pill(
        ui,
        p,
        aurora_i18n::tr!("import-animation-model"),
        icon,
        name.to_owned(),
        p.ink,
        false,
        false,
    );
    let rect = response.rect;
    let tip = if chosen == MeshBody::Own && !possible {
        aurora_i18n::tr!("import-animation-model-own-away")
    } else {
        aurora_i18n::tr!("import-mesh-model-help")
    };
    let response = response.on_hover_text(tip);
    crate::ui::menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        crate::ui::menu::over_window(ui);
        ui.set_min_width(rect.width().max(200.0));
        for (body, icon, name) in choices {
            if crate::ui::menu::check(ui, p, icon, name, chosen == body, true) {
                prefs.mesh_preview_body = body;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of the pose menu, opened, for an AO with these moves.
    fn pose_menu_words(ao: &AoMoves) -> Vec<String> {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let mut prefs = Preferences::default();
        let at = egui::pos2(30.0, 14.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut words = Vec::new();
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
            vec![],
            vec![],
        ] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                events,
                ..Default::default()
            };
            let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                pose_menu(ui, &p, &mut prefs, MeshPose::Standing, ao);
            }));
            words = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
        }
        assert_eq!(
            prefs.mesh_preview_pose,
            Preferences::default().mesh_preview_pose,
            "the choice is kept"
        );
        words
    }

    /// The keys leave a focused view where a drag put it.
    #[test]
    fn a_focused_view_keeps_the_pitch_a_drag_gave_it() {
        let ctx = egui::Context::default();
        let mut view = aurora_render::preview::View {
            pitch: 1.45,
            ..Default::default()
        };
        for key in [None, None, Some(egui::Key::ArrowDown)] {
            let before = view.pitch;
            let events = key.map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
            let input = egui::RawInput {
                events: events.into_iter().collect(),
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                let response = ui.interact(ui.max_rect(), ui.scope_id().with("view"), egui::Sense::click_and_drag());
                response.request_focus();
                stage_keys(ui, &response, &mut view);
            }));
            assert_eq!(view.pitch == before, key.is_none(), "{key:?}: {before} to {}", view.pitch);
        }
    }

    /// Only the moves our AO has an animation for are offered; the menu says
    /// what is missing and leads to the AO window.
    #[test]
    fn the_pose_menu_offers_only_what_the_ao_has() {
        let label = |pose: MeshPose| pose.state().expect("a move").label().to_owned();
        let open = aurora_i18n::tr!("import-mesh-pose-ao-open").to_owned();
        let mut ao = AoMoves {
            animations: std::array::from_fn(|_| vec![Uuid::new_v4()]),
            folders: AoFolders::Read,
        };
        let words = pose_menu_words(&ao);
        assert!(
            words.contains(&label(MeshPose::Running)) && words.contains(&label(MeshPose::Flying)),
            "{words:?}"
        );
        assert!(!words.contains(&open), "nothing is missing: {words:?}");

        ao.animations[2].clear();
        let words = pose_menu_words(&ao);
        assert!(!words.contains(&label(MeshPose::Running)), "{words:?}");
        assert!(words.contains(&label(MeshPose::Walking)) && words.contains(&open), "{words:?}");
        let missing = aurora_i18n::tr!("import-mesh-pose-ao-missing", poses = label(MeshPose::Running));
        assert!(words.iter().any(|w| *w == *missing), "{words:?}");

        ao.animations = Default::default();
        let words = pose_menu_words(&ao);
        assert!(
            !words.contains(&label(MeshPose::Standing)),
            "no move, on the button either: {words:?}"
        );
        assert!(
            words.iter().any(|w| w == aurora_i18n::tr!("import-mesh-pose-ao-none")) && words.contains(&open),
            "{words:?}"
        );

        ao.folders = AoFolders::Loading;
        let words = pose_menu_words(&ao);
        assert!(
            words.iter().any(|w| w == aurora_i18n::tr!("ao-loading")) && !words.contains(&open),
            "{words:?}"
        );
    }

    /// The menus over the stage, which is opaque, blur the window: the world
    /// behind it showed through them (human report, 2026-12-21).
    #[test]
    fn the_menus_over_the_stage_blur_the_window() {
        for pose in [false, true] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let mut prefs = Preferences::default();
            let mut frosted = false;
            let at = egui::pos2(30.0, 14.0);
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let steps = [
                vec![],
                vec![egui::Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
                vec![],
            ];
            for events in steps {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 500.0))),
                    events,
                    ..Default::default()
                };
                crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    if pose {
                        pose_menu(ui, &p, &mut prefs, MeshPose::Walking, &AoMoves::default());
                    } else {
                        body_menu(ui, &p, &mut prefs, MeshBody::Own, true);
                    }
                    frosted = !crate::ui::menu::over_windows(ui.ctx()).is_empty();
                }));
            }
            assert!(egui::Popup::is_any_open(&ctx), "the click opened the menu");
            assert!(frosted, "pose menu: {pose}");
        }
    }

    /// A model freed and another made after it never reads the first one's
    /// floor, even at the same address.
    #[test]
    fn a_new_model_never_takes_a_freed_one_s_floor() {
        let ctx = egui::Context::default();
        let model = |z: f32| {
            Arc::new(aurora_render::preview::Model {
                parts: Vec::new(),
                center: glam::Vec3::new(0.0, 0.0, z),
                radius: 1.0,
            })
        };
        let first = model(5.0);
        let at = Arc::as_ptr(&first) as usize;
        crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| assert_eq!(floor(ui, &first), 4.0)));
        drop(first);
        // the allocator hands the freed place on when it can: look for it
        let mut made = Vec::new();
        let next = loop {
            let next = model(9.0);
            if Arc::as_ptr(&next) as usize == at || made.len() == 64 {
                break next;
            }
            made.push(next);
        };
        crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| assert_eq!(floor(ui, &next), 8.0)));
    }

    /// The floor the worker measured is the one used, for each model shown
    /// in turn, however many: none is measured again on the frame loop.
    #[test]
    fn floors_measured_by_the_worker_stay_for_each_model_shown() {
        let ctx = egui::Context::default();
        let model = |z: f32| {
            Arc::new(aurora_render::preview::Model {
                parts: Vec::new(),
                center: glam::Vec3::new(0.0, 0.0, z),
                radius: 1.0,
            })
        };
        let (a, b) = (model(5.0), model(9.0));
        assert_eq!(lowest(&a), 4.0, "the foot of the bounds without vertices");
        // what the worker measured (here unlike the bounds, so it shows)
        remember_floor(&ctx, &a, -1.0);
        remember_floor(&ctx, &b, -2.0);
        // however many models are shown after them, the live ones keep
        // the floors their worker measured
        let others: Vec<_> = (0..40).map(|i| model(i as f32)).collect();
        for (i, other) in others.iter().enumerate() {
            remember_floor(&ctx, other, -10.0 - i as f32);
        }
        // a freed model leaves the table
        let freed = model(1.0);
        remember_floor(&ctx, &freed, 0.0);
        drop(freed);
        remember_floor(&ctx, &others[0], -10.0);
        let kept = ctx.data(|data| data.get_temp::<Floors>(floors_key()).map_or(0, |floors| floors.len()));
        assert_eq!(kept, 2 + others.len(), "every live model, the freed one dropped");
        for _ in 0..2 {
            crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
                assert_eq!(floor(ui, &a), -1.0);
                assert_eq!(floor(ui, &b), -2.0);
                assert_eq!(floor(ui, &others[39]), -49.0);
            }));
        }
    }
}
