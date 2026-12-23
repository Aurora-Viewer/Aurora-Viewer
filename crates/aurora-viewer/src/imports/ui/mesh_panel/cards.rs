// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloatermodelpreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, LOD suffix presets, My preset)
//   [Firestorm] newview/llmodelpreview.cpp
//     Copyright (C) 2020, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, physics shape presets)
//   [Firestorm] newview/skins/default/xui/en/floater_model_preview.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A mesh's settings in the import window, as cards: its levels of detail,
//! one line each; its physics; its model options as tiles; and the rest
//! (normals, file name endings, joints, journal) under Advanced.
//!
//! The options and their rules are LLFloaterModelPreview's
//! (indra/newview/llfloatermodelpreview.cpp, floater_model_preview.xml,
//! originally LGPL 2.1); the layout is the import window's (human design,
//! 2026-11-28).

use super::*;

/// A card of the settings column: its face, its title and a muted note on
/// the right of the title.
pub(in crate::imports::ui) fn card(ui: &mut egui::Ui, p: &Palette, title: &str, note: &str, body: impl FnOnce(&mut egui::Ui)) {
    card_with(ui, p, None, title, note, None, body);
}

/// A card whose title may follow a status mark (the checks card).
pub(in crate::imports::ui) fn card_marked(
    ui: &mut egui::Ui,
    p: &Palette,
    mark: Option<(&str, egui::Color32)>,
    title: &str,
    note: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    card_with(ui, p, mark, title, note, None, body);
}

/// A card with a note beside its title and an (i) that says `hint`.
pub(in crate::imports::ui) fn card_hint_note(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    note: &str,
    hint: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    card_with(ui, p, None, title, note, Some(hint), body);
}

fn card_with(
    ui: &mut egui::Ui,
    p: &Palette,
    mark: Option<(&str, egui::Color32)>,
    title: &str,
    note: &str,
    hint: Option<&str>,
    body: impl FnOnce(&mut egui::Ui),
) {
    let face = crate::imports::ui::type_cards::card_face(p);
    egui::Frame::new()
        .fill(face)
        .stroke(crate::imports::ui::type_cards::card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            super::super::type_cards::card_header(ui, p, title, note, mark, hint, None);
            ui.add_space(6.0);
            body(ui);
        });
    ui.add_space(8.0);
}

/// The source of a level, as the Second Life viewer's lod_source combo lists it
/// (floater_model_preview.xml): Load from file, Generate Auto / Precise /
/// Sloppy / Reliable, Use LoD above (not for High). A LiveMesh level made
/// in Blender reads "Blender".
fn source_label(source: mesh::LodSource) -> &'static str {
    match source {
        mesh::LodSource::File => aurora_i18n::tr!("import-lod-from-file"),
        mesh::LodSource::Legacy => aurora_i18n::tr!("import-lod-gen-auto"),
        mesh::LodSource::Precise => aurora_i18n::tr!("import-lod-gen-precise"),
        mesh::LodSource::Sloppy => aurora_i18n::tr!("import-lod-gen-sloppy"),
        mesh::LodSource::Reliable => aurora_i18n::tr!("import-lod-gen-reliable"),
        mesh::LodSource::Above => aurora_i18n::tr!("import-lod-use-above"),
    }
}

/// A level's source as its button in the Levels card says it, short: the
/// menu under it gives the full names of [`source_label`].
fn source_short(source: mesh::LodSource) -> &'static str {
    match source {
        mesh::LodSource::File => aurora_i18n::tr!("import-lod-short-file"),
        mesh::LodSource::Legacy => aurora_i18n::tr!("import-lod-short-auto"),
        mesh::LodSource::Precise => aurora_i18n::tr!("import-lod-short-precise"),
        mesh::LodSource::Sloppy => aurora_i18n::tr!("import-lod-short-sloppy"),
        mesh::LodSource::Reliable => aurora_i18n::tr!("import-lod-short-reliable"),
        mesh::LodSource::Above => aurora_i18n::tr!("import-lod-short-above"),
    }
}

/// The triangles a level holds now: what was prepared, else its file, else
/// the whole model for High.
pub(in crate::imports::ui) fn level_triangles(draft: &mesh::Draft, level: usize, triangles: usize) -> Option<usize> {
    draft
        .prepared
        .as_ref()
        .map(|prepared| {
            prepared
                .lods
                .iter()
                .filter_map(|models| models[level].as_ref())
                .map(|model| model.triangles())
                .sum::<usize>()
        })
        .or_else(|| {
            draft.lods[level]
                .file
                .as_ref()
                .map(|scene| scene.models.iter().map(|model| model.triangles()).sum())
        })
        .or_else(|| (level == 3).then_some(triangles))
}

/// The mesh's cards. True when a setting that rebuilds the preview changed.
#[allow(clippy::too_many_arguments)]
pub(in crate::imports::ui) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &mut Entry,
    prefs: &mut Preferences,
    actions: &mut Vec<Action>,
    preparing: bool,
) {
    let id = entry.id;
    let from_live = entry.from_live;
    let shaping = super::super::type_cards::shaping(entry);
    let Some(Source::Mesh(draft)) = &mut entry.source else { return };
    let old = draft.options.clone();
    let before_lod = draft.preview_lod;
    let before_joint = draft.inspector.selected_joint.clone();
    let mut changed = false;
    // the price's progress and its Cancel are on the Land impact card's
    // line, the shape's in "Checked for you" (one spinner per job)
    let triangles = draft.scene.models.iter().map(|model| model.triangles()).sum::<usize>();
    changed |= super::impact::show(ui, p, id, draft, triangles, shaping);
    card(
        ui,
        p,
        aurora_i18n::tr!("import-lods"),
        aurora_i18n::tr!("import-lod-card-hint"),
        |ui| {
            changed |= levels(ui, p, id, draft, actions, from_live, triangles);
        },
    );
    model(ui, p, id, draft);
    // shown for any skinned mesh: one with joints Second Life does not
    // know says so there, and its weights cannot go up
    if draft.inspector.avatar.has_skin {
        rigging(ui, p, id, draft);
    }
    // Collision folds to its tiles alone, above Advanced (human request,
    // 2026-12-06); for a mesh worn as rigged it starts folded and says why
    // it hardly matters (round 14 board 5, 2026-12-14): a worn item never
    // collides, its shape is only used once it is rezzed
    let preset = preset_there(ui.ctx(), &prefs.mesh_physics_preset);
    let worn = draft.inspector.avatar.valid() && draft.options.skin;
    let (fold_id, note, open) = if worn {
        ("import_collision_open_worn", aurora_i18n::tr!("import-collision-note-worn"), false)
    } else {
        ("import_collision_open", aurora_i18n::tr!("import-collision-note"), true)
    };
    changed |= super::super::type_cards::fold_frame(ui, p, fold_id, aurora_i18n::tr!("import-collision"), note, open, |ui, unfolded| {
        ui.add_space(8.0);
        physics(ui, p, id, draft, actions, preparing, preset, unfolded)
    });
    super::super::type_cards::fold_card(
        ui,
        p,
        ("import_mesh_advanced", id),
        aurora_i18n::tr!("import-advanced"),
        aurora_i18n::tr!("import-advanced-note"),
        |ui| advanced(ui, p, id, draft, prefs, actions),
    );
    // the rig preview marks the joint chosen in the joint list
    let joint_moved = draft.show_joints && before_joint != draft.inspector.selected_joint;
    if draft.finish_edit(&old, changed) || before_lod != draft.preview_lod || joint_moved {
        entry.invalidate_preview();
    }
}

/// The last answer to whether the file saved as My preset is there, and
/// the check under way: one check at a time, so a slow one (a folder on a
/// network share) is never replaced before it answers.
#[derive(Clone)]
struct PresetCheck {
    path: String,
    asked: f64,
    /// Not answered yet, there, not there.
    answer: Arc<std::sync::atomic::AtomicU8>,
    pending: Arc<std::sync::atomic::AtomicBool>,
}

impl PresetCheck {
    const MISSING: u8 = 2;
    /// How long an answer stands before the file is asked about again.
    const AGAIN: f64 = 5.0;
    fn new(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            asked: f64::NEG_INFINITY,
            answer: Arc::default(),
            pending: Arc::default(),
        }
    }
    /// Whether to ask again at `now`: the last answer is old and no check
    /// is under way.
    fn due(&self, now: f64) -> bool {
        !self.pending.load(std::sync::atomic::Ordering::Relaxed) && now - self.asked > Self::AGAIN
    }
    /// Asks on a thread of its own; the last answer stands until it comes.
    fn start(&mut self, now: f64, wake: Option<egui::Context>) {
        use std::sync::atomic::Ordering;
        self.asked = now;
        self.pending.store(true, Ordering::Relaxed);
        let (file, answer, pending) = (std::path::PathBuf::from(&self.path), self.answer.clone(), self.pending.clone());
        let spawned = std::thread::Builder::new().name("import-preset-check".into()).spawn(move || {
            answer.store(if file.is_file() { 1 } else { Self::MISSING }, Ordering::Relaxed);
            pending.store(false, Ordering::Relaxed);
            if let Some(wake) = wake {
                wake.request_repaint();
            }
        });
        if let Err(error) = spawned {
            log::warn!("import: could not check the preset file: {error}");
            self.pending.store(false, Ordering::Relaxed);
        }
    }
    /// Until the first answer it counts as there.
    fn there(&self) -> bool {
        self.answer.load(std::sync::atomic::Ordering::Relaxed) != Self::MISSING
    }
}

/// Whether the file saved as My preset is there, asked off the frame loop
/// (a folder on a network share can take seconds to answer) and again every
/// few seconds. Until the first answer it counts as there: loading it asks
/// again on its worker, and a file gone loads nothing.
fn preset_there(ctx: &egui::Context, path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let key = egui::Id::unique("import_preset_there");
    let now = ctx.input(|input| input.time);
    let mut check = ctx
        .data(|data| data.get_temp::<PresetCheck>(key))
        .filter(|check| check.path == path)
        .unwrap_or_else(|| PresetCheck::new(path));
    if check.due(now) {
        check.start(now, Some(ctx.clone()));
        ctx.data_mut(|data| data.insert_temp(key, check.clone()));
    }
    check.there()
}

/// A level's line in the Levels card, and the height of the controls in it.
const LEVEL_ROW: f32 = 38.0;
const CONTROL: f32 = 26.0;
/// The error threshold a level's bar spans, from its left end (the most) to
/// its right end (none). A typed value may go up to 100 %, as in the Legacy
/// Viewer's spinner.
const ERROR_SPAN: f32 = 0.1;

/// Where a number of triangles sits on a level's bar: the square root of its
/// part of the model's, so the far levels, a few % of High, still read.
pub(in crate::imports::ui) fn bar_position(count: usize, whole: usize) -> f32 {
    (count as f32 / whole.max(1) as f32).clamp(0.0, 1.0).sqrt()
}

/// The number of triangles at a point of a level's bar (0 left, 1 right).
pub(in crate::imports::ui) fn bar_triangles(x: f32, whole: usize) -> usize {
    (whole as f32 * x.clamp(0.0, 1.0).powi(2)).round() as usize
}

/// Where an error threshold sits on a level's bar: none at the right end.
fn error_position(error: f32) -> f32 {
    1.0 - (error / ERROR_SPAN).clamp(0.0, 1.0).sqrt()
}

/// The error threshold at a point of a level's bar.
fn bar_error(x: f32) -> f32 {
    (1.0 - x.clamp(0.0, 1.0)).powi(2) * ERROR_SPAN
}

/// What clicking a level's number shows to type: its triangle target, or
/// its error threshold in %.
fn limit_text(lod: &mesh::Lod) -> String {
    if lod.error_mode {
        // two decimals, more when the value needs them: a typed 0.004 %
        // must not read back as 0.00
        let mut text = format!("{:.6}", f64::from(lod.error) * 100.0);
        while text.ends_with('0') && text.split('.').nth(1).is_some_and(|decimals| decimals.len() > 2) {
            text.pop();
        }
        aurora_i18n::number_text(&text)
    } else {
        lod.triangles.to_string()
    }
}

/// Reads a typed limit: digits for a number of triangles (separators
/// skipped), a decimal for an error threshold in % (a comma counts as the
/// point). None when nothing usable was typed.
pub(in crate::imports::ui) fn typed_limit(text: &str, error_mode: bool) -> Option<f64> {
    if error_mode {
        let cleaned: String = text
            .chars()
            .map(|c| if c == ',' { '.' } else { c })
            .filter(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        cleaned.parse::<f64>().ok().map(|value| value.clamp(0.0, 100.0))
    } else {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        digits.parse::<f64>().ok()
    }
}

/// Lays `add` out in `rect`, left to right and centred on its height.
/// `rect` lies in space already taken: a child that allocates nothing, so
/// the cursor stays below that space (a scope would set it back up to
/// `rect`'s bottom, and the next level line covered the shown one's
/// outline: human report, round 14 grid test).
fn in_rect<R>(ui: &mut egui::Ui, rect: egui::Rect, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add(&mut child)
}

/// A short choice button: its value and a chevron, opening a menu.
fn pill(ui: &mut egui::Ui, p: &Palette, rect: egui::Rect, id: egui::Id, text: &str) -> egui::Response {
    let response = ui.interact(rect, id, egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let face = if response.hovered() || open {
        p.raised.lerp_to_gamma(p.ink, 0.08)
    } else {
        p.raised
    };
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, face);
    widgets::paint_elided(
        ui,
        text,
        egui::pos2(rect.left() + 9.0, rect.center().y),
        rect.width() - 30.0,
        egui::FontId::proportional(12.5),
        p.ink,
    );
    let chevron = egui::Rect::from_center_size(egui::pos2(rect.right() - 12.0, rect.center().y), Vec2::splat(13.0));
    super::super::studio::paint_icon(ui, "chevron-down", chevron, p.muted);
    response
}

/// The four levels, High first, one line each (human design, round 8,
/// 2026-11-30): the name (click the line to see it in the preview), its
/// source as a short button with its menu (and "Limit by" at its foot), a
/// bar of the triangles it keeps against the model's (drag it to set the
/// limit), and the triangles it keeps, which a click turns into a field to
/// type the limit in. The level that makes most of the download weight is
/// lit in gold, as the Land impact card names it.
fn levels(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    draft: &mut mesh::Draft,
    actions: &mut Vec<Action>,
    from_live: bool,
    triangles: usize,
) -> bool {
    use crate::ui::menu;
    let mut changed = false;
    let hot = super::impact::hot_level(draft);
    let typing_key = egui::Id::unique(("import_lod_typing", id));
    // the level whose number is being typed, the text, and whether the field
    // still has to take the keyboard
    let mut typing: Option<(usize, String, bool)> = ui.data(|data| data.get_temp(typing_key));
    let radius = ui.visuals().window_corner_radius;
    let small = ui.visuals().widgets.inactive.corner_radius;
    let width = ui.available_width();
    ui.spacing_mut().item_spacing.y = 5.0;
    let list_top = ui.cursor().top();
    // a held bar pulls the levels under it: their fills follow their limits
    let mut any_held = false;
    for level in (0..4).rev() {
        let shown = draft.preview_lod == level;
        let actual = level_triangles(draft, level, triangles);
        let (row, row_response) = ui.allocate_exact_size(Vec2::new(width, LEVEL_ROW), egui::Sense::click());
        if shown {
            ui.painter().rect_filled(row, radius, p.violet.gamma_multiply(0.14));
            ui.painter().rect_stroke(
                row,
                radius,
                crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.violet.gamma_multiply(0.5))),
                egui::StrokeKind::Inside,
            );
        } else {
            // each level an AO list row: its own face in the card, lighter
            // under the pointer (coherence mockup, board 3)
            let face = p.bar.lerp_to_gamma(p.raised, if row_response.hovered() { 0.95 } else { 0.78 });
            ui.painter().rect_filled(row, radius, face);
        }
        if row_response.on_hover_text(aurora_i18n::tr!("import-lod-preview-help")).clicked() {
            draft.preview_lod = level;
        }
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("import_lod_card", id, level)), row));
        let inner = row.shrink2(Vec2::new(8.0, 0.0));
        let middle_y = row.center().y;
        // the name: the line's highlight says which level is shown
        widgets::paint_elided(
            ui,
            lod_label(level),
            egui::pos2(inner.left() + 2.0, middle_y),
            70.0,
            egui::FontId::proportional(13.0),
            if shown { p.violet_pale } else { p.ink },
        );
        // the source and its menu
        let lod = &draft.lods[level];
        let blender = from_live && lod.source == mesh::LodSource::File && lod.path.is_none() && (level == 3 || lod.file.is_some());
        let source_rect = egui::Rect::from_min_size(egui::pos2(inner.left() + 74.0, middle_y - CONTROL * 0.5), Vec2::new(92.0, CONTROL));
        let source_text = if blender {
            aurora_i18n::tr!("blender-live-title")
        } else {
            source_short(lod.source)
        };
        let source_button = pill(ui, p, source_rect, egui::Id::unique(("import_lod_source", id, level)), source_text);
        let mut picked = None;
        let mut edited = false;
        menu::dropdown(&source_button, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            ui.set_min_width(220.0);
            for choice in [
                mesh::LodSource::File,
                mesh::LodSource::Legacy,
                mesh::LodSource::Precise,
                mesh::LodSource::Sloppy,
                mesh::LodSource::Reliable,
                mesh::LodSource::Above,
            ] {
                if (level < 3 || choice != mesh::LodSource::Above)
                    && menu::check(ui, p, "", source_label(choice), draft.lods[level].source == choice, true)
                {
                    picked = Some(choice);
                }
            }
            if !matches!(draft.lods[level].source, mesh::LodSource::File | mesh::LodSource::Above) {
                menu::separator(ui, p);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(aurora_i18n::tr!("import-lod-limit-by")).size(12.0).color(p.muted));
                    let mut by = usize::from(draft.lods[level].error_mode);
                    if widgets::segmented(
                        ui,
                        p,
                        &mut by,
                        &[
                            (aurora_i18n::tr!("import-lod-limit-triangles"), false),
                            (aurora_i18n::tr!("import-lod-limit-error"), false),
                        ],
                    ) {
                        draft.lods[level].error_mode = by == 1;
                        // a level limited by triangles again is a ceiling
                        // for the ones under it
                        draft.fit_lod_targets();
                        edited = true;
                    }
                });
            }
        });
        if let Some(source) = picked
            && source != draft.lods[level].source
        {
            if source == mesh::LodSource::File && level < 3 && draft.lods[level].file.is_none() {
                actions.push(Action::MeshFile(id, level));
            } else {
                draft.lods[level].source = source;
                if !matches!(source, mesh::LodSource::File | mesh::LodSource::Above) && !draft.lods[level].error_mode {
                    // a level generated by triangles starts under the one
                    // above it; one limited by error keeps its saved target
                    // for when it is limited by triangles again
                    draft.set_lod_target(level, draft.lods[level].triangles);
                }
                // a level of its own file or of triangles is a ceiling for
                // the ones under it
                draft.fit_lod_targets();
                edited = true;
            }
        }
        // the count, then what sits between the source and it
        let count_rect = egui::Rect::from_min_size(egui::pos2(inner.right() - 64.0, middle_y - 12.0), Vec2::new(64.0, 24.0));
        let middle = egui::Rect::from_min_max(
            egui::pos2(source_rect.right() + 8.0, middle_y - CONTROL * 0.5),
            egui::pos2(count_rect.left() - 8.0, middle_y + CONTROL * 0.5),
        );
        let generated = !matches!(draft.lods[level].source, mesh::LodSource::File | mesh::LodSource::Above);
        let mut held = false;
        match draft.lods[level].source {
            mesh::LodSource::File => {
                ui.painter().rect_filled(middle, small, p.bar);
                let name = middle.shrink2(Vec2::new(9.0, 0.0)).with_max_x(middle.right() - 30.0);
                in_rect(ui, name, |ui| {
                    if blender {
                        // the row follows Blender until the confirmation
                        // (imports::live): no longer a frozen snapshot here
                        ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("import-live-level")).color(p.muted)).truncate())
                            .on_hover_text(aurora_i18n::tr!("blender-live-levels-note"));
                    } else {
                        source_path(ui, p, draft.lods[level].path.as_deref());
                    }
                });
                let browse = egui::Rect::from_min_max(egui::pos2(middle.right() - 28.0, middle.top()), middle.right_bottom());
                if in_rect(ui, browse, |ui| {
                    widgets::icon_button(ui, p, "folder-open-filled", aurora_i18n::tr!("import-browse"), true)
                }) {
                    actions.push(Action::MeshFile(id, level));
                }
            }
            mesh::LodSource::Above => {
                widgets::paint_elided(
                    ui,
                    &aurora_i18n::tr!("import-lod-same-as", level = lod_label(level + 1)),
                    egui::pos2(middle.left() + 2.0, middle_y),
                    middle.width(),
                    egui::FontId::proportional(12.5),
                    p.muted,
                );
            }
            _ => {
                let track = egui::Rect::from_min_max(
                    egui::pos2(middle.left(), middle_y - 11.0),
                    egui::pos2(middle.right(), middle_y + 11.0),
                );
                // the whole height of the line takes the drag, not only the bar
                let reach = egui::Rect::from_min_max(
                    egui::pos2(track.left() - 4.0, row.top()),
                    egui::pos2(track.right() + 4.0, row.bottom()),
                );
                let bar = ui.interact(
                    reach,
                    egui::Id::unique(("import_lod_bar", id, level)),
                    egui::Sense::click_and_drag(),
                );
                let error_mode = draft.lods[level].error_mode;
                let at = |lod: &mesh::Lod| {
                    if lod.error_mode {
                        error_position(lod.error)
                    } else {
                        bar_position(lod.triangles, triangles)
                    }
                };
                // held: it follows the pointer from the press on, without
                // waiting for the drag to start; a press on the handle keeps
                // the handle under the pointer where it was taken
                let grab_key = egui::Id::unique(("import_lod_grab", id, level));
                held = bar.is_pointer_button_down_on();
                if held && let Some(pointer) = bar.interact_pointer_pos() {
                    let x = track.left() + track.width() * at(&draft.lods[level]);
                    let offset = ui.data(|data| data.get_temp::<f32>(grab_key)).unwrap_or_else(|| {
                        let offset = if (pointer.x - x).abs() <= 8.0 { pointer.x - x } else { 0.0 };
                        ui.data_mut(|data| data.insert_temp(grab_key, offset));
                        offset
                    });
                    let x = (pointer.x - offset - track.left()) / track.width().max(1.0);
                    let moved = if error_mode {
                        let error = bar_error(x);
                        let moved = draft.lods[level].error != error;
                        draft.lods[level].error = error;
                        moved
                    } else {
                        draft.set_lod_target(level, bar_triangles(x, triangles))
                    };
                    if moved {
                        draft.lod_moved();
                    }
                    draft.preview_lod = level;
                } else {
                    ui.data_mut(|data| data.remove::<f32>(grab_key));
                }
                let bar = bar.on_hover_cursor(if held { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                let lit = hot.filter(|(hot, _)| *hot == level);
                // the shared slider (coherence mockup, board 3): a thin
                // track, its fill, a round knob; the level that weighs most
                // in gold, its share said on hover
                let bar = match lit.filter(|_| !held) {
                    Some((_, share)) => {
                        bar.on_hover_text(aurora_i18n::tr!("import-lod-hot", percent = aurora_i18n::number(share * 100.0, 0)))
                    }
                    None => bar,
                };
                let thin = egui::Rect::from_center_size(track.center(), Vec2::new(track.width(), 6.0));
                ui.painter().rect_filled(thin, widgets::TRACK_RADIUS, p.field);
                // the fill ends at the handle, the limit (human request,
                // 2026-11-30): what came out is the count beside it, which
                // can stay above the limit where seams stop the reduction
                let target = at(&draft.lods[level]);
                let shown_fill = ui.ctx().animate_value_with_time(
                    egui::Id::unique(("import_lod_fill", id, level)),
                    target,
                    if held || any_held { 0.0 } else { 0.12 },
                );
                let fill = thin.with_max_x(thin.left() + thin.width() * shown_fill);
                let fill_colour = if held {
                    p.violet_light
                } else if lit.is_some() {
                    p.amber.gamma_multiply(0.85)
                } else {
                    p.violet
                };
                ui.painter().rect_filled(fill, widgets::TRACK_RADIUS, fill_colour);
                let x = track.left() + track.width() * target;
                let knob = if held || bar.hovered() { 8.0 } else { 7.0 };
                ui.painter()
                    .circle_filled(egui::pos2(x, middle_y), knob + 3.0, p.violet.gamma_multiply(0.35));
                ui.painter().circle_filled(egui::pos2(x, middle_y), knob, p.on_accent);
                // the levels are made again once the bar is let go, not on
                // every step of the drag
                edited |= bar.drag_stopped() || bar.clicked();
            }
        }
        let thin = level == 0 && actual.is_some_and(|count| count * 20 < triangles);
        let result_help = actual.map_or(String::new(), |count| {
            aurora_i18n::tr!(
                "import-lod-result-help",
                remaining = aurora_i18n::number(count as f64 * 100.0 / triangles.max(1) as f64, 1),
                original = aurora_i18n::number(triangles as f64, 0)
            )
        });
        let typing_here = typing.as_ref().is_some_and(|(at, _, _)| *at == level) && generated;
        if typing_here {
            if let Some((_, text, take_focus)) = typing.as_mut() {
                let field_id = egui::Id::unique(("import_lod_typed", id, level));
                // the same box as the number it replaces: painted here, the
                // field inside it frameless with the number's inset, so a
                // click changes nothing of its size (human report, 2026-12-07)
                ui.painter().rect_filled(count_rect, small, p.bar);
                ui.painter().rect_stroke(
                    count_rect,
                    small,
                    crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.7))),
                    egui::StrokeKind::Inside,
                );
                let output = in_rect(ui, count_rect, |ui| {
                    egui::TextEdit::singleline(text)
                        .id(field_id)
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::symmetric(6, 0))
                        .align(egui::Align2::RIGHT_CENTER)
                        .font(egui::FontId::proportional(13.0))
                        .desired_width(count_rect.width() - 12.0)
                        .min_size(count_rect.size())
                        .char_limit(12)
                        .show(ui)
                });
                if *take_focus {
                    *take_focus = false;
                    output.response.request_focus();
                    let mut state = output.state;
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(text.chars().count()),
                    )));
                    state.store(ui.ctx(), field_id);
                } else if output.response.lost_focus() {
                    // Enter or a click elsewhere keeps the value, Escape leaves
                    // it, and so does leaving the field untouched (the saved
                    // value stays as it is, not as shown)
                    if !ui.input(|input| input.key_pressed(egui::Key::Escape))
                        && *text != limit_text(&draft.lods[level])
                        && let Some(value) = typed_limit(text, draft.lods[level].error_mode)
                    {
                        if draft.lods[level].error_mode {
                            draft.lods[level].error = (value / 100.0) as f32;
                        } else {
                            draft.set_lod_target(level, value as usize);
                        }
                        draft.preview_lod = level;
                        edited = true;
                    }
                    typing = None;
                }
            }
        } else {
            let sense = if generated { egui::Sense::click() } else { egui::Sense::hover() };
            let count = ui.interact(count_rect, egui::Id::unique(("import_lod_count", id, level)), sense);
            if generated && count.hovered() {
                ui.painter().rect_filled(count_rect, small, p.bar);
                ui.painter().rect_stroke(
                    count_rect,
                    small,
                    crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.muted.gamma_multiply(0.3))),
                    egui::StrokeKind::Inside,
                );
            }
            let shown_count = if draft.lods[level].source == mesh::LodSource::Above {
                level_triangles(draft, level + 1, triangles).or(actual)
            } else {
                actual
            };
            // while a bar is held, its count is the limit it asks for
            let shown_count = if held && !draft.lods[level].error_mode {
                Some(draft.lods[level].triangles)
            } else {
                shown_count
            };
            let text = shown_count.map_or_else(|| "—".to_owned(), |count| aurora_i18n::number(count as f64, 0));
            ui.painter().text(
                egui::pos2(count_rect.right() - 6.0, middle_y),
                egui::Align2::RIGHT_CENTER,
                text,
                egui::FontId::proportional(13.0),
                if held {
                    p.violet_pale
                } else if thin {
                    p.amber
                } else {
                    p.ink
                },
            );
            let help = if generated {
                format!("{result_help}\n{}", aurora_i18n::tr!("import-lod-type-help"))
            } else {
                result_help
            };
            let count = if generated {
                count.on_hover_cursor(egui::CursorIcon::Text)
            } else {
                count
            };
            if count.on_hover_text(help.trim()).clicked() {
                typing = Some((level, limit_text(&draft.lods[level]), true));
            }
        }
        any_held |= held;
        if edited {
            draft.preview_lod = level;
            changed = true;
        }
    }
    // a level file above holds fewer triangles than the levels under it
    // need to keep every material: say so, and offer the level above
    if let Some((level, file_level, file)) = draft.file_floor_conflict() {
        let needed = mesh::minimum_lod_triangles(&draft.scene);
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let (glyph, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
            super::super::studio::paint_icon(ui, "alert-triangle-filled", glyph, p.warn);
            ui.add(
                egui::Label::new(
                    RichText::new(aurora_i18n::tr!(
                        "import-lod-file-floor",
                        level = super::super::lod_label(level),
                        file = super::super::lod_label(file_level),
                        has = aurora_i18n::number(file as f64, 0),
                        needed = aurora_i18n::number(needed as f64, 0)
                    ))
                    .size(12.0)
                    .color(p.muted),
                )
                .wrap(),
            );
        });
        if widgets::action_button(
            ui,
            p,
            "arrow-up",
            aurora_i18n::tr!("import-lod-use-above"),
            widgets::ActionKind::Flat,
            Vec2::new(0.0, CONTROL),
        )
        .clicked()
        {
            draft.lods[level].source = mesh::LodSource::Above;
            draft.preview_lod = level;
            changed = true;
        }
    }
    // a drag that ended without its bar let go here (the window closed
    // mid-drag): the edit is finished now
    if !any_held && draft.lods_moved {
        changed = true;
    }
    super::super::studio::hold_place(ui, egui::Id::unique(("import_levels_place", id)), list_top, changed);
    ui.data_mut(|data| match typing {
        Some(typing) => {
            data.insert_temp(typing_key, typing);
        }
        None => data.remove::<(usize, String, bool)>(typing_key),
    });
    changed
}

/// Exact fit's presets over the convex decomposition's settings (fill mode,
/// resolution, most hulls, vertices per hull, error tolerance). Balanced is
/// the Second Life viewer's defaults (mesh::Options); Fast and Precise are Aurora
/// shortcuts over the same settings; Custom shows all five.
const QUALITIES: [(u32, u32, u32, u32, f32); 3] = [(0, 200_000, 4, 16, 1.0), (0, 400_000, 8, 32, 1.0), (0, 1_200_000, 16, 64, 1.0)];

/// A shape tile's height.
const TILE: f32 = 32.0;

fn quality(options: &mesh::Options) -> Option<usize> {
    QUALITIES.iter().position(|(fill, resolution, hulls, vertices, tolerance)| {
        options.fill_mode == *fill
            && options.resolution == *resolution
            && options.max_hulls == *hulls
            && options.max_vertices == *vertices
            && (options.tolerance - tolerance).abs() < 1e-6
    })
}

/// One shape tile of the Collision card: a glyph, its name, a line under it.
fn shape_tile(ui: &mut egui::Ui, p: &Palette, rect: egui::Rect, name: &str, line: &str, on: bool) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(("import_shape", name)), egui::Sense::click());
    // one part of the shared choice switch (coherence mockup, board 3): the
    // chosen one raised, its name and triangle count side by side
    let small = ui.visuals().widgets.inactive.corner_radius;
    if on {
        ui.painter().rect_filled(rect, small, p.raised);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, small, p.raised.gamma_multiply(0.45));
    }
    let ink = if on || response.hovered() { p.ink } else { p.muted };
    let font = if on {
        egui::FontId::new(12.5, crate::ui::fonts::semibold(ui.ctx()))
    } else {
        egui::FontId::proportional(12.5)
    };
    let name_galley = ui.painter().layout_no_wrap(name.to_owned(), font.clone(), ink);
    let figure = ui
        .painter()
        .layout_no_wrap(line.to_owned(), egui::FontId::proportional(11.0), ink.gamma_multiply(0.75));
    let room = rect.width() - 8.0;
    let with_figure = !line.is_empty() && name_galley.size().x + 5.0 + figure.size().x <= room;
    let width = if with_figure {
        name_galley.size().x + 5.0 + figure.size().x
    } else {
        name_galley.size().x.min(room)
    };
    let x = rect.center().x - width * 0.5;
    let name_w = name_galley.size().x;
    widgets::paint_elided(ui, name, egui::pos2(x, rect.center().y), room, font, ink);
    if with_figure {
        widgets::paint_row_text(ui.painter(), figure, x + name_w + 5.0, rect.center().y, ink.gamma_multiply(0.75));
    }
    let response = if !line.is_empty() && !with_figure {
        response.on_hover_text(line)
    } else {
        response
    };
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    response
}

/// The Collision card's well, under its tiles: three lines in a box of a
/// fixed height, so that nothing under it moves from one shape to another
/// (human request, round 8, 2026-11-30).
const WELL_LINE: f32 = 38.0;
const WELL: f32 = WELL_LINE * 3.0 + 14.0;

/// The Collision card (human design, 2026-11-29; round 8, 2026-11-30): one
/// question, what shape it bumps with, answered by tiles (the Legacy
/// Viewer's physics level of detail: no shape of its own, a level, and the
/// other shapes: a bounding box, its physics file, Aurora's cube, hexagon
/// and user preset), then a well of three lines that keeps its height: what
/// the shape takes (how many triangles a level keeps, or which other shape),
/// Exact fit (the convex decomposition: Analyze) with its presets, and what
/// the server will get. The rules are LLFloaterModelPreview's.
/// `preset`: a file is saved as My preset and still there. `unfolded`: the
/// card is open; folded, it shows its tiles alone.
#[allow(clippy::too_many_arguments)]
fn physics(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    draft: &mut mesh::Draft,
    actions: &mut Vec<Action>,
    preparing: bool,
    preset: bool,
    unfolded: bool,
) -> bool {
    use crate::ui::menu;
    let old_source = draft.options.physics_source;
    let mut changed = false;
    let triangles: usize = draft.scene.models.iter().map(|model| model.triangles()).sum();
    let others = [
        (4, aurora_i18n::tr!("import-bounding-box")),
        (5, aurora_i18n::tr!("import-shape-file")),
        (6, aurora_i18n::tr!("import-physics-cube")),
        (7, aurora_i18n::tr!("import-physics-hex")),
        (8, aurora_i18n::tr!("import-shape-preset")),
    ];
    // the other shape chosen last, which the Other tile picks again
    let last_key = egui::Id::unique(("import_shape_other", id));
    let mut last_other = ui.data(|data| data.get_temp::<i32>(last_key)).unwrap_or(4);
    let other = others.iter().find(|(source, _)| *source == draft.options.physics_source);
    if let Some((source, _)) = other {
        last_other = *source;
    }
    // the shapes as one choice switch: no shape of its own, the four
    // levels, and the others
    let (switch, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), TILE), egui::Sense::hover());
    ui.painter().rect_filled(switch, ui.visuals().window_corner_radius, p.field);
    let row_rect = switch.shrink(3.0);
    let gap = 2.0;
    let width = (row_rect.width() - gap * 5.0) / 6.0;
    let cell = |index: usize| {
        egui::Rect::from_min_size(
            egui::pos2(row_rect.left() + index as f32 * (width + gap), row_rect.top()),
            Vec2::new(width, row_rect.height()),
        )
    };
    if shape_tile(
        ui,
        p,
        cell(0),
        aurora_i18n::tr!("import-shape-hull"),
        "",
        draft.options.physics_source == -1,
    )
    .on_hover_text(aurora_i18n::tr!("import-check-physics-detail"))
    .clicked()
    {
        draft.options.physics_source = -1;
    }
    for level in 0..4 {
        let count = level_triangles(draft, level, triangles).map_or_else(
            || "—".to_owned(),
            |n| aurora_i18n::tr!("import-shape-tris", count = aurora_i18n::number(n as f64, 0)),
        );
        if shape_tile(
            ui,
            p,
            cell(level + 1),
            lod_label(level),
            &count,
            draft.options.physics_source == level as i32,
        )
        .clicked()
        {
            draft.options.physics_source = level as i32;
        }
    }
    let other_name = match other {
        Some((_, name)) => *name,
        None => aurora_i18n::tr!("import-shape-more"),
    };
    if shape_tile(ui, p, cell(5), other_name, "", other.is_some()).clicked() && other.is_none() {
        draft.options.physics_source = last_other;
    }
    ui.data_mut(|data| data.insert_temp(last_key, last_other));
    if draft.options.physics_source != old_source {
        draft.options.decompose = false;
    }
    let old_exact = draft.options.decompose;
    let source = draft.options.physics_source;
    // folded, the card keeps its tiles alone
    super::super::type_cards::reveal(ui, egui::Id::unique(("import_collision_well", id)), unfolded, |ui| {
        // the well: its lines swap with a short fade, its height stays
        ui.add_space(8.0);
        let (well, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), WELL), egui::Sense::hover());
        ui.painter()
            .rect_filled(well, ui.visuals().window_corner_radius, p.bar.lerp_to_gamma(p.raised, 0.18));
        let fade_key = egui::Id::unique(("import_shape_fade", id));
        let now = ui.input(|input| input.time);
        let (faded_for, since) = ui.data(|data| data.get_temp::<(i32, f64)>(fade_key)).unwrap_or((source, f64::MIN));
        let since = if faded_for == source { since } else { now };
        ui.data_mut(|data| data.insert_temp(fade_key, (source, since)));
        let fade_time = f64::from(ui.style().animation_time);
        let opacity = if fade_time > 0.0 {
            ((now - since) / fade_time).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        if opacity < 1.0 {
            ui.ctx().request_repaint();
        }
        let inner = well.shrink2(Vec2::new(10.0, (WELL - WELL_LINE * 3.0) * 0.5));
        let line = |index: usize| {
            egui::Rect::from_min_size(
                egui::pos2(inner.left(), inner.top() + index as f32 * WELL_LINE),
                Vec2::new(inner.width(), WELL_LINE),
            )
        };
        let label = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).size(12.5).strong());
        };
        // line 1: what the shape takes
        in_rect(ui, line(0), |ui| {
            ui.multiply_opacity(opacity);
            match source {
                -1 => {
                    ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("import-shape-hull-line")).size(12.0).color(p.muted)).wrap());
                }
                0..=3 => {
                    label(ui, aurora_i18n::tr!("import-retain-short"));
                    let kept = level_triangles(draft, source as usize, triangles)
                        .map(|count| (count as f32 * draft.options.retain).round() as usize);
                    let count = kept.map_or_else(
                        || "—".to_owned(),
                        |n| aurora_i18n::tr!("import-shape-tris", count = aurora_i18n::number(n as f64, 0)),
                    );
                    let count_galley = ui
                        .painter()
                        .layout_no_wrap(count.clone(), egui::FontId::proportional(11.5), p.muted);
                    ui.spacing_mut().slider_width = (ui.available_width() - count_galley.size().x - 90.0).max(60.0);
                    let mut retain = draft.options.retain * 100.0;
                    if ui
                        .add(egui::Slider::new(&mut retain, 1.0..=100.0).suffix(" %").max_decimals(0))
                        .on_hover_text(aurora_i18n::tr!("import-retain-help"))
                        .changed()
                    {
                        draft.options.retain = retain * 0.01;
                    }
                    ui.label(RichText::new(count).size(12.0).color(p.muted));
                }
                _ => {
                    label(ui, aurora_i18n::tr!("import-shape"));
                    let name = other.map_or(aurora_i18n::tr!("import-bounding-box"), |(_, name)| *name);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(150.0, CONTROL), egui::Sense::hover());
                    let button = pill(ui, p, rect, egui::Id::unique(("import_shape_others", id)), name);
                    menu::dropdown(&button, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                        ui.set_min_width(180.0);
                        for (choice, name) in others {
                            if menu::check(ui, p, "", name, draft.options.physics_source == choice, true) {
                                pick_shape(draft, choice);
                            }
                        }
                    });
                    match source {
                        // no file yet: one button that says what to do (human
                        // report, 2026-12-06: the folder icon alone went unseen)
                        5 if draft.physics_path.is_none() => {
                            if choose_button(ui, p) {
                                actions.push(Action::MeshFile(id, 4));
                            }
                        }
                        5 => {
                            let room = (ui.available_width() - 64.0).max(40.0);
                            ui.allocate_ui(Vec2::new(room, CONTROL), |ui| {
                                source_path(ui, p, draft.physics_path.as_deref());
                            });
                            if widgets::icon_button(ui, p, "folder-open-filled", aurora_i18n::tr!("import-browse"), true) {
                                actions.push(Action::MeshFile(id, 4));
                            }
                            if draft.physics_path.is_some()
                                && widgets::icon_button(ui, p, "device-floppy", aurora_i18n::tr!("import-save-preset"), true)
                            {
                                actions.push(Action::PhysicsPreset(id, true));
                            }
                        }
                        // nothing saved as My preset yet: Firestorm loads
                        // nothing then; here the line says how to make one
                        8 if !preset => {
                            if choose_button(ui, p) {
                                actions.push(Action::MeshFile(id, 8));
                            }
                            if draft.physics_path.is_some() && flat_button(ui, p, aurora_i18n::tr!("import-save-preset")).clicked() {
                                actions.push(Action::PhysicsPreset(id, true));
                            } else if draft.physics_path.is_none() {
                                ui.add(
                                    egui::Label::new(RichText::new(aurora_i18n::tr!("import-preset-none")).size(12.0).color(p.muted))
                                        .truncate(),
                                )
                                .on_hover_text(aurora_i18n::tr!("import-preset-none"));
                            }
                        }
                        8 => {
                            if flat_button(ui, p, aurora_i18n::tr!("import-load-preset")).clicked() {
                                actions.push(Action::PhysicsPreset(id, false));
                            }
                            if draft.physics_path.is_some() && flat_button(ui, p, aurora_i18n::tr!("import-save-preset")).clicked() {
                                actions.push(Action::PhysicsPreset(id, true));
                            }
                        }
                        _ => {
                            let about = match source {
                                6 => aurora_i18n::tr!("import-shape-cube-line"),
                                7 => aurora_i18n::tr!("import-shape-hex-line"),
                                _ => aurora_i18n::tr!("import-shape-bounds-line"),
                            };
                            ui.add(egui::Label::new(RichText::new(about).size(12.0).color(p.muted)).truncate());
                        }
                    }
                }
            }
        });
        // line 2: Exact fit, run as soon as it is turned on, and its presets
        let decomposable = source >= 0;
        let open = draft.options.decompose && decomposable;
        in_rect(ui, line(1), |ui| {
            let help = if decomposable {
                aurora_i18n::tr!("import-exact-help")
            } else {
                aurora_i18n::tr!("import-exact-needs-shape")
            };
            let mut exact = open;
            let switch = ui
                .add_enabled_ui(decomposable, |ui| {
                    // the label first, its switch after it, as every
                    // switch row (coherence mockup, board 3)
                    ui.label(RichText::new(aurora_i18n::tr!("import-exact")).size(13.0));
                    ui.add_space(4.0);
                    widgets::switch(ui, p, &mut exact)
                })
                .inner;
            switch.on_hover_text(help);
            if exact != open {
                draft.options.decompose = exact;
                if exact {
                    draft.preview_physics = true;
                    changed = true;
                }
            }
            let custom_key = egui::Id::unique(("import_quality_custom", id));
            let mut custom = ui.data(|data| data.get_temp::<bool>(custom_key)).unwrap_or(false);
            let mut picked = if custom { 3 } else { quality(&draft.options).unwrap_or(3) };
            let labels = [
                (aurora_i18n::tr!("import-quality-fast"), false),
                (aurora_i18n::tr!("import-quality-balanced"), false),
                (aurora_i18n::tr!("import-quality-precise"), false),
                (aurora_i18n::tr!("import-quality-custom"), false),
            ];
            let notes = [
                aurora_i18n::tr!("import-quality-fast-note"),
                aurora_i18n::tr!("import-quality-balanced-note"),
                aurora_i18n::tr!("import-quality-precise-note"),
                aurora_i18n::tr!("import-quality-custom-note"),
            ];
            let size = widgets::segmented_size(ui, &labels);
            let mut open_custom = false;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let track = ui
                    .add_enabled_ui(open, |ui| {
                        ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let (changed, pressed) = widgets::segmented_pressed(ui, p, &mut picked, &labels);
                            // Custom pressed again, by a click anywhere on it
                            // or the keyboard, opens its settings again
                            if !changed && pressed == Some(3) {
                                open_custom = true;
                            }
                            if changed {
                                custom = picked == 3;
                                open_custom = custom;
                                if let Some((fill, resolution, hulls, vertices, tolerance)) = QUALITIES.get(picked) {
                                    draft.options.fill_mode = *fill;
                                    draft.options.resolution = *resolution;
                                    draft.options.max_hulls = *hulls;
                                    draft.options.max_vertices = *vertices;
                                    draft.options.tolerance = *tolerance;
                                }
                            }
                        })
                        .response
                    })
                    .inner
                    .on_hover_text(notes[picked.min(3)]);
                menu::dropdown_held(&track, p, open_custom, Some((egui::RectAlign::BOTTOM_END, 4.0)), |ui| {
                    custom_settings(ui, p, id, draft)
                });
            });
            ui.data_mut(|data| data.insert_temp(custom_key, custom));
        });
        // line 3: what the server will get as its collision shape
        let own_shape = source != -1;
        let figures = draft.prepared.as_ref().filter(|_| own_shape).map(|prepared| {
            let active = &prepared.hulls;
            let hulls: usize = active.iter().map(|physics| physics.hulls.len()).sum();
            if hulls > 0 {
                (
                    active
                        .iter()
                        .flat_map(|physics| &physics.hulls)
                        .map(|hull| hull.indices.len())
                        .sum::<usize>(),
                    active
                        .iter()
                        .flat_map(|physics| &physics.hulls)
                        .map(|hull| hull.vertices.len())
                        .sum::<usize>(),
                    hulls,
                )
            } else {
                (
                    prepared.physics.iter().flatten().map(|m| m.triangles()).sum(),
                    prepared
                        .physics
                        .iter()
                        .flatten()
                        .flat_map(|m| &m.faces)
                        .map(|f| f.vertices.len())
                        .sum(),
                    0,
                )
            }
        });
        let bad = draft.prepared.as_ref().map_or(0, |prepared| prepared.degenerate_triangles);
        let analyzing = preparing && draft.prepared.is_none() && own_shape;
        in_rect(ui, line(2), |ui| {
            // the chip first, at the right end; the figures take what is left,
            // triangles first, and leave out those that would run into it
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if analyzing {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("import-collision-analyzing"))
                            .size(12.0)
                            .color(p.muted),
                    );
                    ui.spinner();
                } else if bad > 0 {
                    if collision_chip(ui, p, true, &aurora_i18n::tr!("import-collision-bad", count = bad), true)
                        .on_hover_text(aurora_i18n::tr!("import-physics-convex-help"))
                        .clicked()
                    {
                        // the Legacy-parity repair (footer): convex hulls for the
                        // collision shape only, the visual levels unchanged
                        draft.options.decompose = true;
                        draft.preview_physics = true;
                        changed = true;
                    }
                } else if !own_shape || figures.is_some() {
                    collision_chip(ui, p, false, aurora_i18n::tr!("import-collision-ready"), false);
                }
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if !own_shape {
                        ui.add(
                            egui::Label::new(
                                RichText::new(aurora_i18n::tr!("import-collision-builtin"))
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .truncate(),
                        );
                        return;
                    }
                    for (value, what) in [
                        (figures.map(|f| f.0), aurora_i18n::tr!("import-stat-triangles")),
                        (figures.map(|f| f.1), aurora_i18n::tr!("import-stat-vertices")),
                        (figures.map(|f| f.2), aurora_i18n::tr!("import-stat-hulls")),
                    ] {
                        let number = value.map_or_else(|| "—".to_owned(), |n| aurora_i18n::number(n as f64, 0));
                        let width = ui
                            .painter()
                            .layout_no_wrap(number.clone(), egui::FontId::proportional(13.0), p.ink)
                            .size()
                            .x
                            + ui.painter()
                                .layout_no_wrap(what.to_owned(), egui::FontId::proportional(11.5), p.muted)
                                .size()
                                .x
                            + ui.spacing().item_spacing.x * 2.0;
                        if width > ui.available_width() {
                            break;
                        }
                        ui.label(
                            RichText::new(number)
                                .size(13.0)
                                .strong()
                                .color(if value.is_some() { p.ink } else { p.muted }),
                        );
                        ui.label(RichText::new(what).size(12.0).color(p.muted));
                        ui.add_space(6.0);
                    }
                });
            });
        });
    });
    let pressed = draft.options.physics_source != old_source || draft.options.decompose != old_exact || changed;
    // a shape that needs a file asks for it as it is chosen: its physics
    // file opens the file picker when none is loaded yet, My preset loads
    // the saved file at once, as Firestorm's user preset does
    // (LLModelPreview::loadPhysicsPreset, indra/newview/llmodelpreview.cpp)
    if draft.options.physics_source != old_source {
        actions.extend(shape_chosen(id, draft, preset));
    }
    super::super::studio::hold_place(ui, egui::Id::unique(("import_collision_place", id)), row_rect.top(), pressed);
    changed
}

/// Collision shape `choice` picked from the menu: Exact fit is for one
/// shape, so it goes off only when the shape changes, as with the tiles; a
/// click on the checked shape changes nothing.
fn pick_shape(draft: &mut mesh::Draft, choice: i32) {
    if draft.options.physics_source != choice {
        draft.options.physics_source = choice;
        draft.options.decompose = false;
    }
}

/// What choosing collision shape `draft.options.physics_source` asks for:
/// File opens the picker with no file loaded, My preset loads its saved file.
/// My preset with no file saved or found has nothing to load: the file kept
/// (one loaded before) is no longer My preset's, so it is not priced as it.
fn shape_chosen(id: Uuid, draft: &mut mesh::Draft, preset: bool) -> Option<Action> {
    match draft.options.physics_source {
        5 if draft.physics_path.is_none() => Some(Action::MeshFile(id, 4)),
        8 if preset => Some(Action::PhysicsPreset(id, false)),
        8 => {
            draft.physics_preset = false;
            None
        }
        _ => None,
    }
}

/// The chip at the end of the Collision card's last line: a green "Ready",
/// or the amber count of the triangles the server refuses with its Repair.
fn collision_chip(ui: &mut egui::Ui, p: &Palette, warn: bool, text: &str, repair: bool) -> egui::Response {
    let colour = if warn { p.warn } else { p.success };
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), colour);
    let action = repair.then(|| {
        ui.painter().layout_no_wrap(
            aurora_i18n::tr!("import-collision-repair").to_owned(),
            egui::FontId::proportional(11.0),
            p.ink,
        )
    });
    let width = 8.0 + 13.0 + 6.0 + galley.size().x + action.as_ref().map_or(8.0, |a| 6.0 + a.size().x + 14.0 + 3.0);
    let sense = if repair { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 24.0), sense);
    let small = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(rect, small, colour.gamma_multiply(0.14));
    let icon = egui::Rect::from_center_size(egui::pos2(rect.left() + 14.5, rect.center().y), Vec2::splat(13.0));
    super::super::studio::paint_icon(ui, if warn { "alert-triangle-filled" } else { "circle-check-filled" }, icon, colour);
    let text_left = icon.right() + 6.0;
    ui.painter().galley(
        egui::pos2(text_left, rect.center().y - galley.size().y * 0.5),
        galley.clone(),
        colour,
    );
    if let Some(action) = action {
        let button = egui::Rect::from_min_size(
            egui::pos2(text_left + galley.size().x + 6.0, rect.center().y - 9.0),
            Vec2::new(action.size().x + 14.0, 18.0),
        );
        let face = if response.hovered() { 0.45 } else { 0.3 };
        ui.painter().rect_filled(button, small, colour.gamma_multiply(face));
        ui.painter().galley(
            egui::pos2(button.left() + 7.0, button.center().y - action.size().y * 0.5),
            action,
            p.ink,
        );
    }
    response
}

/// Exact fit's Custom settings, in the menu Custom opens: the five numbers
/// of LLFloaterModelPreview's decomposition panel.
fn custom_settings(ui: &mut egui::Ui, p: &Palette, id: Uuid, draft: &mut mesh::Draft) {
    let fills = [
        aurora_i18n::tr!("import-fill-flood"),
        aurora_i18n::tr!("import-fill-surface"),
        aurora_i18n::tr!("import-fill-raycast"),
    ];
    egui::Frame::new().inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        egui::Grid::new(("import_hull_settings", id))
            .num_columns(2)
            .spacing(Vec2::new(12.0, 6.0))
            .show(ui, |ui| {
                let name = |ui: &mut egui::Ui, text: &str| {
                    ui.label(RichText::new(text).size(12.0).color(p.muted));
                };
                name(ui, aurora_i18n::tr!("import-fill-mode"));
                // a segmented choice, not a combo box: a list of its own
                // would close the menu it sits in
                let mut fill = draft.options.fill_mode.min(2) as usize;
                let labels = fills.map(|label| (label, false));
                if widgets::segmented(ui, p, &mut fill, &labels) {
                    draft.options.fill_mode = fill as u32;
                }
                ui.end_row();
                name(ui, aurora_i18n::tr!("import-voxel-resolution"));
                physics_resolution(ui, 110.0, &mut draft.options.resolution);
                ui.end_row();
                name(ui, aurora_i18n::tr!("import-max-hulls"));
                ui.add_sized(
                    Vec2::new(64.0, 26.0),
                    widgets::restricted_number(
                        egui::DragValue::new(&mut draft.options.max_hulls).range(1..=256),
                        widgets::TextPolicy::Digits,
                    ),
                );
                ui.end_row();
                name(ui, aurora_i18n::tr!("import-hull-vertices"));
                ui.add_sized(
                    Vec2::new(64.0, 26.0),
                    widgets::restricted_number(
                        egui::DragValue::new(&mut draft.options.max_vertices).range(3..=256),
                        widgets::TextPolicy::Digits,
                    ),
                );
                ui.end_row();
                name(ui, aurora_i18n::tr!("import-error-tolerance"));
                ui.add_sized(
                    Vec2::new(64.0, 26.0),
                    widgets::restricted_number(
                        egui::DragValue::new(&mut draft.options.tolerance).range(0.0001..=99.0).speed(0.001),
                        widgets::TextPolicy::Decimal,
                    ),
                );
                ui.end_row();
            });
    });
}

/// "Choose a file", with the folder icon: true when pressed.
fn choose_button(ui: &mut egui::Ui, p: &Palette) -> bool {
    widgets::action_button(
        ui,
        p,
        "folder-open-filled",
        aurora_i18n::tr!("import-shape-choose"),
        ActionKind::Flat,
        Vec2::new(0.0, CONTROL),
    )
    .clicked()
}

/// The size a model goes up at, wide × deep × tall: in centimetres while
/// its longest side is under a metre (human choice, round 8, 2026-11-30),
/// in metres from there.
pub(in crate::imports::ui) fn size_text(dimensions: glam::Vec3) -> String {
    if dimensions.max_element() < 1.0 {
        let cm = |value: f32| aurora_i18n::number(f64::from((value * 100.0).round()), 0);
        aurora_i18n::tr!("import-size-cm", x = cm(dimensions.x), y = cm(dimensions.y), z = cm(dimensions.z))
    } else {
        let m = |value: f32| aurora_i18n::number(f64::from(value), 2);
        aurora_i18n::tr!("import-size-m", x = m(dimensions.x), y = m(dimensions.y), z = m(dimensions.z))
    }
}

/// A chip of the Model card that turns an option on or off: its icon, its
/// short name and a small switch, one click target. `width` None fits the
/// name. Returns true when a click changed `on`.
#[allow(clippy::too_many_arguments)]
fn toggle_chip(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: &str,
    label: &str,
    on: &mut bool,
    enabled: bool,
    tip: &str,
    width: Option<f32>,
) -> bool {
    let font = egui::FontId::proportional(12.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), p.ink);
    let width = width.unwrap_or(9.0 + 14.0 + 7.0 + galley.size().x + 10.0 + 24.0 + 6.0);
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 26.0), sense);
    let response = response.on_hover_text(tip);
    let fade = |colour: egui::Color32| if enabled { colour } else { colour.gamma_multiply(0.4) };
    let small = ui.visuals().widgets.inactive.corner_radius;
    // a label and its switch, not a pill (coherence mockup, board 3): a
    // face only under the pointer
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, small, p.bar.lerp_to_gamma(p.raised, 0.35));
    }
    let lit = *on && enabled;
    let glyph = egui::Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(14.0));
    super::super::studio::paint_icon(ui, icon, glyph, fade(if lit { p.violet_pale } else { p.muted }));
    widgets::paint_elided(
        ui,
        label,
        egui::pos2(glyph.right() + 7.0, rect.center().y),
        rect.right() - 36.0 - glyph.right() - 7.0,
        font,
        fade(p.ink),
    );
    // the shared switch's face, small, at its right end
    let track = egui::Rect::from_center_size(egui::pos2(rect.right() - 18.0, rect.center().y), Vec2::new(24.0, 14.0));
    let t = ui.ctx().animate_bool_responsive(response.id, lit);
    widgets::switch_face(ui, p, track, 10.0, t, lit, enabled);
    if enabled && response.clicked() {
        *on = !*on;
        return true;
    }
    false
}

/// The Model card on one line (human design, round 8, 2026-11-30, made one
/// line 2026-12-06): its title, its size as it goes up, the scale to drag
/// or type, and Textures as a chip; the rigging options have their own card
/// (`rigging`). With it, every option of the Second Life viewer's Upload options
/// tab (floater_model_preview.xml: import scale, dimensions, include
/// textures, skin weights, joint positions, lock scale, pelvis Z offset).
fn model(ui: &mut egui::Ui, p: &Palette, id: Uuid, draft: &mut mesh::Draft) {
    let (dimensions, limit) = draft.dimensions_and_limit();
    let top = ui.cursor().top();
    let before = draft.options.clone();
    // the whole card on one line (human request, 2026-12-06): its title,
    // the size, then the scale to drag or type and Textures
    egui::Frame::new()
        .fill(crate::imports::ui::type_cards::card_face(p))
        .stroke(crate::imports::ui::type_cards::card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let textures = draft.images.len();
                    let note = if draft.options.textures {
                        aurora_i18n::tr!("import-tile-textures-on", count = textures)
                    } else {
                        aurora_i18n::tr!("import-tile-textures-off").to_owned()
                    };
                    toggle_chip(
                        ui,
                        p,
                        "photo-filled",
                        aurora_i18n::tr!("import-chip-textures"),
                        &mut draft.options.textures,
                        true,
                        &format!("{}: {note}", aurora_i18n::tr!("import-include-textures")),
                        None,
                    );
                    ui.add_space(2.0);
                    let most = limit.max(0.01);
                    ui.add_sized(
                        Vec2::new(60.0, 26.0),
                        egui::DragValue::new(&mut draft.options.scale)
                            .range(0.01..=most)
                            .speed(0.01)
                            .prefix("× ")
                            .max_decimals(3),
                    )
                    .on_hover_text(aurora_i18n::tr!("import-scale"));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        // the shared header's type: semibold title, muted
                        // description beside it
                        let title = egui::FontId::new(14.0, crate::ui::fonts::semibold(ui.ctx()));
                        ui.label(
                            RichText::new(aurora_i18n::tr!("import-model-card"))
                                .font(title)
                                .color(p.ink.gamma_multiply(0.94)),
                        );
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(size_text(dimensions)).size(12.5).color(p.muted)).truncate())
                            .on_hover_text(aurora_i18n::tr!("import-size-axes"));
                    });
                },
            );
        });
    ui.add_space(8.0);
    super::super::studio::hold_place(ui, egui::Id::unique(("import_model_place", id)), top, before != draft.options);
}

/// The Rigging card of a rigged mesh (round 14 board 5, 2026-12-14): how
/// it follows the avatar, its bones and Fitted Mesh bones in a pill, then
/// one row each for skin weights, joint positions, lock scale and the
/// pelvis offset. The Second Life viewer's Upload options tab holds the same
/// four (floater_model_preview.xml), with its rules: joints need weights,
/// lock scale needs joints.
pub(super) fn rigging(ui: &mut egui::Ui, p: &Palette, id: Uuid, draft: &mut mesh::Draft) {
    let avatar = draft.inspector.avatar.clone();
    let rigged = avatar.valid() && draft.options.skin;
    let moved = avatar.moved();
    let bones = avatar.joints.len().saturating_sub(avatar.fitted);
    let pill = if avatar.fitted > 0 {
        aurora_i18n::tr!("import-rig-pill-fitted", bones = bones, fitted = avatar.fitted)
    } else {
        aurora_i18n::tr!("import-rig-pill", bones = bones)
    };
    let top = ui.cursor().top();
    let before = draft.options.clone();
    egui::Frame::new()
        .fill(crate::imports::ui::type_cards::card_face(p))
        .stroke(crate::imports::ui::type_cards::card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 22.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    count_pill(ui, p, &pill);
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        super::super::type_cards::card_header(
                            ui,
                            p,
                            aurora_i18n::tr!("import-rig-card"),
                            aurora_i18n::tr!("import-rig-card-note"),
                            None,
                            None,
                            None,
                        );
                    });
                },
            );
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            // unknown joints: the weights cannot go up, as the Second Life
            // viewer turns its Include skin weights off and greys it out
            // (LLFloaterModelPreview, mRigValidJointUpload)
            if avatar.unknown {
                ui.label(RichText::new(aurora_i18n::tr!("import-avatar-unknown")).color(p.warn));
                draft.options.skin = false;
                draft.options.joints = false;
                draft.options.lock_scale = false;
            }
            let state = if draft.options.skin {
                aurora_i18n::tr!("import-rig-weights-on")
            } else {
                aurora_i18n::tr!("import-tile-weights-off")
            };
            if super::super::type_cards::option_row(
                ui,
                p,
                "bone-filled",
                aurora_i18n::tr!("import-rig-weights"),
                state,
                &mut draft.options.skin,
                !avatar.unknown,
            ) {
                draft.preview_weights = draft.options.skin;
                // Rig preview comes back on with the weights, in the
                // Weights view (not under the collision one)
                draft.show_joints = draft.options.skin;
                draft.preview_physics &= !draft.options.skin;
                if !draft.options.skin {
                    draft.options.joints = false;
                    draft.options.lock_scale = false;
                    draft.show_overrides = false;
                }
            }
            let state = if !rigged {
                aurora_i18n::tr!("import-tile-needs-weights").to_owned()
            } else if avatar.unknown || avatar.too_many {
                aurora_i18n::tr!("import-tile-joints-warning").to_owned()
            } else if moved > 0 {
                aurora_i18n::tr!("import-rig-joints-moved", count = moved)
            } else {
                aurora_i18n::tr!("import-rig-joints-none").to_owned()
            };
            if super::super::type_cards::option_row(
                ui,
                p,
                "arrows-vertical",
                aurora_i18n::tr!("import-rig-joints"),
                &state,
                &mut draft.options.joints,
                rigged,
            ) {
                if draft.preview_weights {
                    draft.show_overrides = draft.options.joints;
                }
                if !draft.options.joints {
                    draft.options.lock_scale = false;
                }
            }
            let lockable = rigged && draft.options.joints;
            let state = if lockable {
                aurora_i18n::tr!("import-rig-lock-state")
            } else {
                aurora_i18n::tr!("import-tile-needs-joints")
            };
            super::super::type_cards::option_row(
                ui,
                p,
                "lock-filled",
                aurora_i18n::tr!("import-chip-lock"),
                state,
                &mut draft.options.lock_scale,
                lockable,
            );
            let state = if !rigged {
                aurora_i18n::tr!("import-tile-needs-weights")
            } else if draft.options.pelvis == 0.0 {
                aurora_i18n::tr!("import-rig-pelvis-drag")
            } else {
                aurora_i18n::tr!("import-tile-pelvis-moved")
            };
            super::super::type_cards::row_face(
                ui,
                p,
                "arrow-autofit-height-filled",
                aurora_i18n::tr!("import-rig-pelvis"),
                state,
                draft.options.pelvis != 0.0 && rigged,
                rigged,
                egui::Sense::hover(),
                |ui| pelvis_chip(ui, p, &mut draft.options.pelvis, rigged, 96.0),
            );
        });
    ui.add_space(8.0);
    super::super::studio::hold_place(ui, egui::Id::unique(("import_rigging_place", id)), top, before != draft.options);
}

/// A count in a quiet pill at a card header's right end.
fn count_pill(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), p.muted);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(galley.size().x + 16.0, 20.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.field);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.muted);
}

/// The pelvis offset as a value to drag sideways (double click: back to the
/// file's value).
fn pelvis_chip(ui: &mut egui::Ui, p: &Palette, pelvis: &mut f32, enabled: bool, width: f32) {
    let sense = if enabled {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 26.0), sense);
    let note = if *pelvis == 0.0 {
        aurora_i18n::tr!("import-tile-pelvis-file")
    } else {
        aurora_i18n::tr!("import-tile-pelvis-moved")
    };
    let tip = if enabled {
        format!(
            "{}: {note}\n{}",
            aurora_i18n::tr!("import-pelvis-offset"),
            aurora_i18n::tr!("import-tile-drag-help")
        )
    } else {
        format!(
            "{}: {}",
            aurora_i18n::tr!("import-pelvis-offset"),
            aurora_i18n::tr!("import-tile-needs-weights")
        )
    };
    let response = response.on_hover_text(tip).on_hover_cursor(if enabled {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::Default
    });
    if enabled {
        if response.double_clicked() {
            *pelvis = 0.0;
        } else if response.dragged() {
            *pelvis = (*pelvis + response.drag_delta().x * 0.002).clamp(-3.0, 3.0);
        }
    }
    let fade = |colour: egui::Color32| if enabled { colour } else { colour.gamma_multiply(0.4) };
    let small = ui.visuals().widgets.inactive.corner_radius;
    let face = if enabled && (response.hovered() || response.dragged()) {
        p.bar.lerp_to_gamma(p.raised, 0.5)
    } else {
        p.bar
    };
    ui.painter().rect_filled(rect, small, face);
    // the value alone: its row names it
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        aurora_i18n::tr!(
            "import-pelvis-value",
            value = format!(
                "{}{}",
                if *pelvis >= 0.0 { "+" } else { "" },
                aurora_i18n::number(f64::from(*pelvis), 3)
            )
        ),
        egui::FontId::proportional(12.5),
        fade(p.ink),
    );
}

/// One card of Advanced (human request, 2026-11-29: inviting for new users):
/// a tinted icon, its title and one plain sentence of what it is for, then
/// its settings, one full-width row each.
fn setting_card(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str, about: &str, body: impl FnOnce(&mut egui::Ui)) {
    let radius = ui.visuals().window_corner_radius;
    egui::Frame::new()
        .fill(p.bar.lerp_to_gamma(p.raised, 0.18))
        .corner_radius(radius)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (badge, _) = ui.allocate_exact_size(Vec2::splat(32.0), egui::Sense::hover());
                ui.painter().rect_filled(badge, radius, p.violet.gamma_multiply(0.22));
                super::super::studio::paint_icon(ui, icon, badge.shrink(8.0), p.violet_pale);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(title).strong());
                    ui.add(egui::Label::new(RichText::new(about).size(12.0).color(p.muted)).wrap());
                });
            });
            ui.add_space(6.0);
            body(ui);
        });
    ui.add_space(8.0);
}

/// Advanced: the rest of LLFloaterModelPreview, in plain words. Shading
/// (generate normals, crease angle); how the next file starts out (Aurora's
/// load settings); the file names that find a level or a physics file
/// beside the model, with their presets and an example of each; the
/// avatar's joints; the log; and the reset.
fn advanced(ui: &mut egui::Ui, p: &Palette, id: Uuid, draft: &mut mesh::Draft, prefs: &mut Preferences, actions: &mut Vec<Action>) {
    use super::super::type_cards::row;
    setting_card(
        ui,
        p,
        "sun-filled",
        aurora_i18n::tr!("import-adv-shading"),
        aurora_i18n::tr!("import-adv-shading-about"),
        |ui| {
            row(
                ui,
                p,
                aurora_i18n::tr!("import-adv-normals"),
                aurora_i18n::tr!("import-adv-normals-help"),
                |ui| {
                    widgets::switch(ui, p, &mut draft.options.normals);
                },
            );
            ui.add_enabled_ui(draft.options.normals, |ui| {
                row(
                    ui,
                    p,
                    aurora_i18n::tr!("import-crease-angle"),
                    aurora_i18n::tr!("import-adv-crease-help"),
                    |ui| {
                        ui.add_sized(
                            Vec2::new(62.0, 26.0),
                            egui::DragValue::new(&mut draft.options.crease)
                                .range(0.0..=180.0)
                                .suffix("\u{00b0}"),
                        );
                    },
                );
            });
        },
    );
    setting_card(
        ui,
        p,
        "file-import",
        aurora_i18n::tr!("import-adv-loading"),
        aurora_i18n::tr!("import-adv-loading-about"),
        |ui| {
            for (label, help, value) in [
                (
                    aurora_i18n::tr!("import-adv-auto-weights"),
                    aurora_i18n::tr!("import-adv-auto-weights-help"),
                    &mut prefs.mesh_auto_weights,
                ),
                (
                    aurora_i18n::tr!("import-adv-show-weights"),
                    aurora_i18n::tr!("import-adv-show-weights-help"),
                    &mut prefs.mesh_auto_preview_weights,
                ),
                (
                    aurora_i18n::tr!("import-adv-reliable"),
                    aurora_i18n::tr!("import-adv-reliable-help"),
                    &mut prefs.mesh_reliable_default,
                ),
            ] {
                row(ui, p, label, help, |ui| {
                    widgets::switch(ui, p, value);
                });
            }
            row(
                ui,
                p,
                aurora_i18n::tr!("import-adv-pieces"),
                aurora_i18n::tr!("import-adv-pieces-help"),
                |ui| {
                    ui.add_sized(
                        Vec2::new(70.0, 26.0),
                        egui::DragValue::new(&mut prefs.mesh_model_limit).range(0..=u32::MAX),
                    );
                },
            );
            row(
                ui,
                p,
                aurora_i18n::tr!("import-adv-timeout"),
                aurora_i18n::tr!("import-adv-timeout-help"),
                |ui| {
                    ui.add_sized(
                        Vec2::new(70.0, 26.0),
                        egui::DragValue::new(&mut prefs.mesh_upload_timeout).range(1..=36000).suffix(" s"),
                    );
                },
            );
        },
    );
    setting_card(
        ui,
        p,
        "files-filled",
        aurora_i18n::tr!("import-adv-names"),
        aurora_i18n::tr!("import-adv-names-about"),
        |ui| {
            let presets = [
                (aurora_i18n::tr!("import-suffix-sl"), ["LOD0", "LOD1", "LOD2", "", "PHYS"]),
                (aurora_i18n::tr!("import-suffix-games"), ["LOD3", "LOD2", "LOD1", "LOD0", "PHYS"]),
                (aurora_i18n::tr!("import-suffix-words"), ["lowest", "low", "med", "high", "phys"]),
            ];
            let mut picked = presets
                .iter()
                .position(|(_, values)| values.iter().zip(&prefs.mesh_suffixes).all(|(a, b)| *a == b.as_str()))
                .unwrap_or(usize::MAX);
            let labels: Vec<(&str, bool)> = presets.iter().map(|(label, _)| (*label, false)).collect();
            if widgets::segmented(ui, p, &mut picked, &labels)
                && let Some((_, values)) = presets.get(picked)
            {
                prefs.mesh_suffixes = values.map(String::from);
            }
            ui.add_space(6.0);
            // one line per role: its name, its ending, the file it would find
            // the High file's name, or one it could have
            let base = draft.lods[3].path.as_ref().and_then(|path| path.file_stem()).map_or_else(
                || match prefs.mesh_suffixes[3].as_str() {
                    "" => "Model".to_owned(),
                    high => format!("Model_{high}"),
                },
                |stem| stem.to_string_lossy().into_owned(),
            );
            let extension = draft.lods[3]
                .path
                .as_ref()
                .and_then(|path| path.extension())
                .map_or_else(|| "dae".to_owned(), |ext| ext.to_string_lossy().into_owned());
            let roles = [
                (3, lod_label(3)),
                (2, lod_label(2)),
                (1, lod_label(1)),
                (0, lod_label(0)),
                (4, aurora_i18n::tr!("import-physics")),
            ];
            egui::Grid::new(("import_file_names", id))
                .num_columns(3)
                .spacing(Vec2::new(12.0, 6.0))
                .show(ui, |ui| {
                    for (slot, label) in roles {
                        ui.label(label);
                        ui.add_sized(
                            Vec2::new(96.0, 24.0),
                            egui::TextEdit::singleline(&mut prefs.mesh_suffixes[slot])
                                .char_limit(32)
                                .hint_text(aurora_i18n::tr!("import-adv-no-ending")),
                        );
                        // the names discovery looks for (files::lods): High
                        // is the file loaded; a slot with no ending is not
                        // looked for
                        let example = if slot == 3 {
                            Some(format!("{base}.{extension}"))
                        } else {
                            crate::imports::files::lods::companion_name(&base, &extension, &prefs.mesh_suffixes, slot)
                        };
                        let example = example.unwrap_or_else(|| aurora_i18n::tr!("import-adv-not-looked-for").to_owned());
                        ui.add(egui::Label::new(RichText::new(example).size(12.0).color(p.muted)).truncate());
                        ui.end_row();
                    }
                });
            ui.add_space(4.0);
            row(
                ui,
                p,
                aurora_i18n::tr!("import-user-physics"),
                aurora_i18n::tr!("import-adv-preset-help"),
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut prefs.mesh_physics_preset).desired_width(150.0));
                },
            );
        },
    );
    let avatar = draft.inspector.avatar.has_skin;
    setting_card(
        ui,
        p,
        "bone-filled",
        aurora_i18n::tr!("import-section-avatar"),
        aurora_i18n::tr!("import-adv-avatar-about"),
        |ui| {
            if avatar {
                avatar_controls(ui, p, id, draft);
            } else {
                ui.label(RichText::new(aurora_i18n::tr!("import-adv-no-joints")).color(p.muted));
            }
        },
    );
    if draft.inspector.unread {
        draft.inspector.unread = false;
    }
    setting_card(
        ui,
        p,
        "list-details-filled",
        aurora_i18n::tr!("import-section-journal"),
        aurora_i18n::tr!("import-adv-log-about"),
        |ui| {
            journal_controls(ui, p, id, draft);
        },
    );
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if action_button(
            ui,
            p,
            "refresh",
            aurora_i18n::tr!("import-reset-settings"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
        )
        .on_hover_text(aurora_i18n::tr!("import-reset-settings-help"))
        .clicked()
        {
            actions.push(Action::ResetMesh(id));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// My preset's file is asked about one check at a time: a check slower
    /// than the five seconds between checks is waited for, never replaced
    /// (its answer would be lost and the last one kept for good), and the
    /// answers follow the file coming and going.
    #[test]
    fn a_slow_preset_check_is_waited_for_and_its_answer_kept() {
        use std::sync::atomic::Ordering;
        let file = std::env::temp_dir().join(format!("aurora-preset-check-{}.dae", uuid::Uuid::new_v4()));
        std::fs::write(&file, b"preset").expect("write");
        let mut check = PresetCheck::new(&file.to_string_lossy());
        let settle = |check: &PresetCheck| {
            for _ in 0..500 {
                if !check.pending.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the check never answered");
        };
        assert!(check.due(0.0) && check.there(), "asked at once, there until it answers");
        check.start(0.0, None);
        settle(&check);
        assert!(check.there());
        std::fs::remove_file(&file).expect("remove");
        assert!(!check.due(4.0), "an answer stands five seconds");
        // a check still under way long after: never a second one
        check.pending.store(true, Ordering::Relaxed);
        assert!(!check.due(60.0), "a slow check is waited for");
        check.pending.store(false, Ordering::Relaxed);
        assert!(check.due(60.0));
        let answer = check.answer.clone();
        check.start(60.0, None);
        settle(&check);
        assert!(!check.there(), "the file gone");
        assert!(Arc::ptr_eq(&answer, &check.answer), "one answer, kept across checks");
    }

    /// An error limit reads back as typed: two decimals, more when the
    /// value needs them, so 0.004 % is not shown as 0.00 and committed.
    #[test]
    fn an_error_limit_reads_back_with_the_decimals_it_needs() {
        let mut lod = crate::imports::tests::mesh_fixture().lods[1].clone();
        lod.error_mode = true;
        for (error, shown) in [(0.00004_f32, "0.004"), (0.01, "1.00"), (0.0125, "1.25"), (0.000_001, "0.0001")] {
            lod.error = error;
            assert_eq!(limit_text(&lod), aurora_i18n::number_text(shown), "{error}");
        }
        lod.error_mode = false;
        lod.triangles = 1234;
        assert_eq!(limit_text(&lod), "1234");
    }

    /// My preset chosen again once its file is gone: the preset loaded
    /// before is no longer counted as it.
    #[test]
    fn my_preset_with_no_file_leaves_the_one_loaded_before_unpriced() {
        let mut draft = crate::imports::tests::mesh_fixture();
        let id = Uuid::new_v4();
        draft.options.physics_source = 8;
        draft.physics_preset = true;
        assert!(matches!(shape_chosen(id, &mut draft, true), Some(Action::PhysicsPreset(_, false))));
        assert!(draft.physics_preset, "loaded again: still My preset's until then");
        assert!(shape_chosen(id, &mut draft, false).is_none());
        assert!(!draft.physics_preset, "nothing found to load");
        draft.options.physics_source = 5;
        assert!(matches!(shape_chosen(id, &mut draft, false), Some(Action::MeshFile(_, 4))));
    }

    /// A level moved while its bar is held drops the price at once: a
    /// window closed before the bar is let go leaves nothing payable.
    #[test]
    fn a_level_moved_mid_drag_drops_its_price_at_once() {
        let mut draft = crate::imports::tests::mesh_fixture();
        draft.quote = Some(aurora_net::inventory::mesh_upload::Quote {
            token: Uuid::new_v4(),
            cost: 10,
            data: Default::default(),
        });
        draft.lod_moved();
        assert!(draft.quote.is_none(), "no price for the old limits");
        assert!(draft.previous_quote.is_some(), "its figures dimmed, as for any change");
        assert!(draft.lods_moved, "the old levels are stale");
    }

    /// The checked shape clicked again in the menu keeps Exact fit; another
    /// shape turns it off.
    #[test]
    fn the_checked_shape_picked_again_keeps_exact_fit() {
        let mut draft = crate::imports::tests::mesh_fixture();
        draft.options.physics_source = 5;
        draft.options.decompose = true;
        pick_shape(&mut draft, 5);
        assert!(draft.options.decompose, "the same shape: Exact fit stays");
        pick_shape(&mut draft, 6);
        assert_eq!(draft.options.physics_source, 6);
        assert!(!draft.options.decompose, "another shape: Exact fit goes");
    }
}
