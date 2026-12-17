// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloaterbvhpreview.cpp, newview/llfloaterimagepreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/floater_animation_bvh_preview.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The import window's settings cards for textures and animations, and the
//! pieces every type's cards share (a labelled row, a row of choice tiles).
//! Materials and sounds lay out their cards in their own panels with these.
//!
//! The options and their rules are the Second Life viewer's: LLFloaterImagePreview
//! (indra/newview/llfloaterimagepreview.cpp) for textures, LLFloaterBvhPreview
//! (indra/newview/llfloaterbvhpreview.cpp, floater_animation_bvh_preview.xml)
//! for animations, both originally LGPL 2.1; the layout is the import
//! window's (human design, 2026-11-28).

use super::*;

pub(super) use super::mesh_panel::card_frame as card;

/// One setting: its name, with a muted line of help under it, on the left,
/// and its control on the right.
pub(super) fn row(ui: &mut egui::Ui, p: &Palette, label: &str, help: &str, control: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        if help.is_empty() {
            // one line: centred on the control, like the rest of the row
            ui.label(label);
        } else {
            let left = (width * 0.5).max(140.0).min(width);
            ui.allocate_ui_with_layout(Vec2::new(left, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(left);
                ui.label(label);
                ui.add(egui::Label::new(RichText::new(help).size(12.0).color(p.muted)).wrap());
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

/// The face of an option row: a tinted icon, its name and its state, and
/// its control on the right. The whole row answers a click when `toggle`.
#[allow(clippy::too_many_arguments)]
pub(super) fn row_face(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: &str,
    title: &str,
    state: &str,
    lit: bool,
    enabled: bool,
    sense: egui::Sense,
    control: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let height = 50.0;
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height),
        if enabled { sense } else { egui::Sense::hover() },
    );
    let radius = ui.visuals().window_corner_radius;
    let hovered = enabled && response.hovered();
    let face = if lit {
        p.bar.lerp_to_gamma(p.violet, 0.14)
    } else if hovered {
        p.bar.lerp_to_gamma(p.raised, 0.6)
    } else {
        p.bar.lerp_to_gamma(p.raised, 0.3)
    };
    ui.painter().rect_filled(rect, radius, face);
    let badge = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.center().y - 15.0), Vec2::splat(30.0));
    ui.painter()
        .rect_filled(badge, radius, if lit { p.violet.gamma_multiply(0.35) } else { p.field });
    let ink = if enabled { p.ink } else { p.muted_dim };
    super::studio::paint_icon(
        ui,
        icon,
        badge.shrink(7.0),
        if !enabled {
            p.muted_dim
        } else if lit {
            p.violet_pale
        } else {
            p.muted
        },
    );
    let text_left = badge.right() + 10.0;
    let control_width = 86.0;
    let text_width = (rect.right() - control_width - text_left).max(30.0);
    let clip = egui::Rect::from_min_max(egui::pos2(text_left, rect.top()), egui::pos2(text_left + text_width, rect.bottom()));
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    painter.text(
        egui::pos2(text_left, rect.center().y - 9.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(13.0),
        ink,
    );
    painter.text(
        egui::pos2(text_left, rect.center().y + 9.0),
        egui::Align2::LEFT_CENTER,
        state,
        egui::FontId::proportional(11.5),
        if lit && enabled { p.violet_pale } else { p.muted },
    );
    let control_rect = egui::Rect::from_min_max(
        egui::pos2(rect.right() - control_width, rect.top()),
        egui::pos2(rect.right() - 10.0, rect.bottom()),
    );
    let mut control_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(control_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    control_ui.add_enabled_ui(enabled, control);
    response
}

/// An on / off option as a row; the row and its switch both toggle it.
/// True when it changed.
pub(super) fn option_row(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str, state: &str, on: &mut bool, enabled: bool) -> bool {
    let before = *on;
    let lit = *on && enabled;
    let mut switched = false;
    let response = row_face(ui, p, icon, title, state, lit, enabled, egui::Sense::click(), |ui| {
        switched = widgets::switch(ui, p, on).changed();
    });
    if response.clicked() && !switched && enabled {
        *on = !*on;
    }
    *on != before
}

/// A card that folds under its header, closed until opened; its state is
/// kept between sessions.
pub(super) fn fold_card(
    ui: &mut egui::Ui,
    p: &Palette,
    salt: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    note: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    fold_frame(ui, p, salt, title, note, false, |ui, open| {
        if open {
            ui.add_space(8.0);
            body(ui);
        }
    });
}

/// A card whose header (its title, its description and a chevron at the
/// right end) folds it; `body` draws what is under it, told whether it is open, so a
/// card can keep a part in sight while folded. The state is kept between
/// sessions.
pub(super) fn fold_frame<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    salt: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    note: &str,
    default_open: bool,
    body: impl FnOnce(&mut egui::Ui, bool) -> R,
) -> R {
    let id = ui.make_persistent_id(salt);
    let mut open = ui.data_mut(|data| data.get_persisted::<bool>(id)).unwrap_or(default_open);
    let inner = egui::Frame::new()
        .fill(card_face(p))
        .stroke(card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let response = card_header(ui, p, title, note, None, None, Some(open));
            if response.clicked() {
                open = !open;
                ui.data_mut(|data| data.insert_persisted(id, open));
            }
            body(ui, open)
        });
    ui.add_space(8.0);
    inner.inner
}

/// The face of the window's cards: lifted off the window's glass, one
/// step lighter, so that each section stands apart (human pick, round 14
/// board 2 "A", 2026-12-14; the old face sat a shade from the glass).
pub(in crate::imports::ui) fn card_face(p: &Palette) -> egui::Color32 {
    p.panel.lerp_to_gamma(p.raised, 0.7)
}

/// A well cut into `surface` for the buttons it holds (the type strip, the
/// answered tips): about ten steps under it, toward the bar, where the
/// near-black field was seventeen and too harsh, and the frosted tries the
/// glass's own tone (human request, round 14 grid test, measured on
/// captures: glass 41 44 54, field 24 27 35).
pub(in crate::imports::ui) fn recess(p: &Palette, surface: egui::Color32) -> egui::Color32 {
    surface.lerp_to_gamma(p.bar, 0.45)
}

/// The hairline round each card (round 14, board 2 "A"); in high contrast
/// the light border every island takes (`widgets::border_stroke`).
pub(in crate::imports::ui) fn card_stroke(p: &Palette) -> egui::Stroke {
    crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.raised.lerp_to_gamma(p.muted_dim, 0.18)))
}

/// A surface painted over `rect` rather than a Frame (the try band's dock
/// and live tile): its `fill` at the cards' radius, with no line, or in high
/// contrast the light border every island takes (`widgets::border_stroke`).
pub(in crate::imports::ui) fn paint_surface(ui: &egui::Ui, p: &Palette, rect: egui::Rect, fill: egui::Color32) {
    ui.painter().rect(
        rect,
        ui.visuals().window_corner_radius,
        fill,
        crate::ui::widgets::border_stroke(p, egui::Stroke::NONE),
        egui::StrokeKind::Inside,
    );
}

/// A card that is only its header, with a control at its right end (the
/// texture's Size menu, coherence mockup board 3).
pub(super) fn header_card(ui: &mut egui::Ui, p: &Palette, title: &str, note: &str, control: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(crate::imports::ui::type_cards::card_face(p))
        .stroke(crate::imports::ui::type_cards::card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 26.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    control(ui);
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        card_header(ui, p, title, note, None, None, None);
                    });
                },
            );
        });
    ui.add_space(8.0);
}

/// A menu button as the AO window's (its order button): an icon, the
/// choice, a chevron (coherence mockup, board 3). The caller opens its menu
/// with `menu::dropdown`.
pub(in crate::imports::ui) fn menu_button(ui: &mut egui::Ui, p: &Palette, icon: Option<&str>, label: &str) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let galley = widgets::elided_galley(ui, RichText::new(label).font(font), (ui.available_width() - 50.0).max(40.0));
    let lead = if icon.is_some() { 10.0 + 14.0 + 7.0 } else { 10.0 };
    let width = lead + galley.size().x + 8.0 + 12.0 + 9.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 26.0), egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let face = if response.hovered() || open {
        p.raised.lerp_to_gamma(p.ink, 0.08)
    } else {
        p.raised
    };
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, face);
    let y = rect.center().y;
    if let Some(icon) = icon {
        widgets::paint_glyph(ui.painter(), icon, egui::pos2(rect.left() + 17.0, y), 14.0, p.violet_pale);
    }
    let label_w = galley.size().x;
    widgets::paint_row_text(ui.painter(), galley, rect.left() + lead, y, p.ink);
    let chevron = if response.hovered() || open { p.ink } else { p.muted };
    widgets::paint_glyph(
        ui.painter(),
        "chevron-down",
        egui::pos2(rect.left() + lead + label_w + 14.0, y),
        13.0,
        chevron,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    response
}

/// The shared slider (coherence mockup, board 3): a thin track with its
/// violet fill and a round knob, its value typed in the field at its right.
/// Returns whether the value changed.
pub(in crate::imports::ui) fn bar_slider(
    ui: &mut egui::Ui,
    p: &Palette,
    id: egui::Id,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    width: f32,
) -> bool {
    // its own left-to-right box: the field stays at its right in a row whose
    // controls are laid out from the right
    ui.allocate_ui_with_layout(
        Vec2::new(width + 60.0, 24.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| slider_parts(ui, p, id, value, range, width),
    )
    .inner
}

fn slider_parts(ui: &mut egui::Ui, p: &Palette, id: egui::Id, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32) -> bool {
    let before = *value;
    let (low, high) = (*range.start(), *range.end());
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 24.0), egui::Sense::click_and_drag());
    let track = egui::Rect::from_center_size(rect.center(), Vec2::new(width - 16.0, 6.0));
    if let Some(pointer) = response.interact_pointer_pos()
        && (response.dragged() || response.clicked() || response.is_pointer_button_down_on())
    {
        let t = ((pointer.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0);
        *value = low + (high - low) * t;
    }
    let t = if high > low {
        ((*value - low) / (high - low)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ui.painter().rect_filled(track, widgets::TRACK_RADIUS, p.field);
    let x = track.left() + track.width() * t;
    ui.painter().rect_filled(
        track.with_max_x(x),
        widgets::TRACK_RADIUS,
        if response.dragged() { p.violet_light } else { p.violet },
    );
    let knob = if response.hovered() || response.dragged() { 8.0 } else { 7.0 };
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), knob + 3.0, p.violet.gamma_multiply(0.35));
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), knob, p.on_accent);
    ui.push_id(id, |ui| {
        ui.add_sized(
            Vec2::new(54.0, 24.0),
            egui::DragValue::new(value).range(low..=high).speed(0.01).fixed_decimals(2),
        );
    });
    *value != before
}

/// Every card's header, as the AO window's slots (human pick, 2026-12-06,
/// board 3 of the coherence mockup): the title, an (i) when there is more
/// to read, its description beside it in muted text (shortened to the room
/// left, whole on hover), and for a card that folds the chevron at the
/// right end, so every title starts at the same edge.
pub(in crate::imports::ui) fn card_header(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    description: &str,
    mark: Option<(&str, egui::Color32)>,
    hint: Option<&str>,
    fold: Option<bool>,
) -> egui::Response {
    let sense = if fold.is_some() {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), sense);
    let y = rect.center().y;
    let ink = if fold.is_some() && response.hovered() {
        p.ink
    } else {
        p.ink.gamma_multiply(0.94)
    };
    let font = egui::FontId::new(14.0, crate::ui::fonts::semibold(ui.ctx()));
    let right = if fold.is_some() { rect.right() - 22.0 } else { rect.right() };
    // a status before the title, as the AO's slots: the check when all is
    // well, the amber triangle while something waits
    let start = match mark {
        Some((icon, tint)) => {
            super::studio::paint_icon(
                ui,
                icon,
                egui::Rect::from_center_size(egui::pos2(rect.left() + 8.0, y), Vec2::splat(16.0)),
                tint,
            );
            rect.left() + 24.0
        }
        None => rect.left(),
    };
    let name = widgets::elided_galley(ui, RichText::new(title).font(font).color(ink), (right - start).max(20.0));
    let mut x = start + name.size().x;
    widgets::paint_row_text(ui.painter(), name, start, y, ink);
    if let Some(hint) = hint {
        let mark = egui::Rect::from_center_size(egui::pos2(x + 13.0, y), Vec2::splat(14.0));
        let over = ui.interact(mark, response.id.with("hint"), egui::Sense::hover());
        super::studio::paint_icon(ui, "info-circle-filled", mark, if over.hovered() { p.ink } else { p.muted_dim });
        over.on_hover_text(hint);
        x = mark.right();
    }
    let room = right - 8.0 - (x + 8.0);
    let response = if !description.is_empty() && room > 24.0 {
        let cut = widgets::paint_elided(
            ui,
            description,
            egui::pos2(x + 8.0, y),
            room,
            egui::FontId::proportional(12.5),
            p.muted,
        );
        if cut { response.on_hover_text(description) } else { response }
    } else if !description.is_empty() {
        // no room to draw it at all: the whole description on hover, as
        // when it is cut short
        response.on_hover_text(description)
    } else {
        response
    };
    if let Some(open) = fold {
        let chevron = egui::Rect::from_center_size(egui::pos2(rect.right() - 8.0, y), Vec2::splat(16.0));
        let tint = if response.hovered() { p.ink } else { p.muted };
        super::studio::paint_icon(ui, if open { "chevron-down" } else { "chevron-right" }, chevron, tint);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, title));
    }
    response
}

/// A part of a card that appears and disappears with its height animated,
/// so the cards under it slide instead of jumping (human request,
/// 2026-11-29).
pub(super) fn reveal(ui: &mut egui::Ui, id: egui::Id, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    state.set_open(open);
    state.show_body_unindented(ui, body);
}

// ---------------------------------------------------------------- texture --

/// The Size tiles of a texture: 512, 1024 and 2048 on the longer side, in
/// the picture's own shape (2:1 gives 512 × 256…). A picture is never made
/// bigger than its file, so a limit that gives a size already offered is
/// left out: a 512 × 256 file shows one tile, not three alike.
pub(super) fn size_tiles(
    file_width: u32,
    file_height: u32,
    options: import_texture::Options,
    limit_texture_size: bool,
) -> Vec<(ImageSizeLimit, (u32, u32))> {
    let mut tiles: Vec<(ImageSizeLimit, (u32, u32))> = Vec::new();
    for limit in [ImageSizeLimit::Size512, ImageSizeLimit::Size1024, ImageSizeLimit::Size2048] {
        let maximum = limit.maximum(limit_texture_size);
        let size = import_texture::dimensions(
            file_width,
            file_height,
            import_texture::Options {
                max_width: maximum,
                max_height: maximum,
                ..options
            },
        );
        if !tiles.iter().any(|(_, seen)| *seen == size) {
            tiles.push((limit, size));
        }
    }
    tiles
}

/// The texture size menu's choices, each with whether it is checked: the
/// Global setting first (the row follows the window's image-size limit,
/// as the Second Life viewer's inherited choice), then the sizes, checked
/// only when the row picked one itself. Picking a checked choice changes
/// nothing, so a click on the size the row already has never pins it.
pub(super) fn size_choices(
    limit: ImageSizeLimit,
    tiles: &[(ImageSizeLimit, (u32, u32))],
    current: (u32, u32),
) -> Vec<(ImageSizeLimit, bool)> {
    std::iter::once((ImageSizeLimit::Default, limit == ImageSizeLimit::Default))
        .chain(
            tiles
                .iter()
                .map(|(tile, size)| (*tile, limit != ImageSizeLimit::Default && *size == current)),
        )
        .collect()
}

/// A texture's cards: the size it goes up at, then, only when there is a
/// choice, its transparency and lossless compression. Its preview is in the
/// preview column.
pub(super) fn texture(ui: &mut egui::Ui, p: &Palette, entry: &mut Entry, prefs: &Preferences, prices: &Prices, actions: &mut Vec<Action>) {
    let Some(Source::Texture(image)) = &entry.source else { return };
    let (file_width, file_height, has_alpha) = (image.width, image.height, matches!(image.components, 2 | 4));
    // the sizes as a menu at the header's right end, each with its fee
    // (coherence mockup, board 3)
    header_card(
        ui,
        p,
        aurora_i18n::tr!("import-card-size"),
        &aurora_i18n::tr!("import-card-size-note", width = file_width, height = file_height),
        |ui| {
            let tiles = size_tiles(file_width, file_height, entry.options, prefs.limit_texture_size);
            let label = |(width, height): (u32, u32)| match prices.cost(Kind::Texture, (width, height)) {
                Some(cost) => format!("{width} × {height} · L$ {cost}"),
                None => format!("{width} × {height}"),
            };
            // the size it goes up at now, whichever limit gave it
            let current = import_texture::dimensions(file_width, file_height, entry.options);
            let button = menu_button(ui, p, None, &label(current));
            let mut picked = None;
            let choices = size_choices(entry.image_size_limit, &tiles, current);
            crate::ui::menu::dropdown(&button, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_min_width(180.0);
                for (index, (limit, checked)) in choices.iter().enumerate() {
                    let text = if index == 0 {
                        aurora_i18n::tr!(
                            "import-image-size-inherit",
                            size = ImageSizeLimit::Default.maximum(prefs.limit_texture_size)
                        )
                    } else {
                        label(tiles[index - 1].1)
                    };
                    if crate::ui::menu::check(ui, p, "", &text, *checked, true) && !checked {
                        picked = Some(*limit);
                    }
                }
            });
            if let Some(limit) = picked {
                entry.image_size_limit = limit;
                entry.sync_image_size(prefs.limit_texture_size);
            }
        },
    );
    let old = entry.options;
    let (width, height) = import_texture::dimensions(file_width, file_height, entry.options);
    // transparency only when there is something to decide (human request,
    // round 14 grid test): an alpha channel that hides nothing, which
    // LLFloaterImagePreview drops; none, or one in use, goes up as it is
    if has_alpha && entry.empty_alpha {
        card(
            ui,
            p,
            aurora_i18n::tr!("import-card-transparency"),
            aurora_i18n::tr!("import-alpha-note-empty"),
            |ui| {
                // the alpha channel itself, small, beside what it means
                ui.horizontal(|ui| {
                    let (thumb, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
                    let radius = ui.visuals().widgets.inactive.corner_radius;
                    ui.painter().rect_filled(thumb, radius, p.field);
                    match &entry.preview_alpha {
                        Some(alpha) => {
                            ui.painter().image(
                                alpha.id(),
                                thumb.shrink(3.0),
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                widgets::PICTURE_TINT,
                            );
                        }
                        None => super::studio::paint_icon(ui, "photo-filled", thumb.shrink(11.0), p.muted_dim),
                    }
                    ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("import-alpha-says-empty")).color(p.ink)).wrap());
                });
                ui.add_space(8.0);
                // the shared choice switch (coherence mockup, board 3)
                let labels = [
                    (aurora_i18n::tr!("import-alpha-keep"), false),
                    (aurora_i18n::tr!("import-alpha-remove"), false),
                ];
                let mut selected = usize::from(entry.options.strip_alpha);
                let tip = if entry.options.strip_alpha {
                    aurora_i18n::tr!("import-alpha-remove-detail")
                } else {
                    aurora_i18n::tr!("import-alpha-keep-detail")
                };
                ui.scope(|ui| widgets::segmented(ui, p, &mut selected, &labels))
                    .response
                    .on_hover_text(tip);
                entry.options.strip_alpha = selected == 1;
            },
        );
    }
    // lossless only where it is offered: a choice for small textures, and
    // nothing to say for the others
    if width * height <= 128 * 128 {
        header_card(
            ui,
            p,
            aurora_i18n::tr!("import-lossless"),
            aurora_i18n::tr!("import-lossless-help"),
            |ui| {
                widgets::switch(ui, p, &mut entry.options.lossless_small);
            },
        );
    }
    if old != entry.options {
        entry.preview_generation += 1;
        actions.push(Action::Preview(entry.id));
    }
}

// -------------------------------------------------------------- animation --

/// An animation's card: how it plays (human pick, 2026-12-05, mockup C):
/// the priority as a ladder of its seven values, the loop's switch, and the
/// four exact times, typed here and dragged on the preview's player (the
/// loop's ends and the ramps' diamonds, `animation_controls::transport`),
/// where their effect is watched. The hand pose and expression keep what
/// the file says (human decision, 2026-12-05: the Face and hands card was
/// taken out). Edits a copy of its header, as the details column applies
/// the changes in one place.
///
/// Firestorm's floater_animation_bvh_preview.xml types the loop's ends in
/// percent and in frames; here they are typed in seconds, snapped to the
/// file's frames when it has them, with the frame and the percent written
/// under each (a visible difference, noted in TASKS.md).
pub(super) fn animation(ui: &mut egui::Ui, p: &Palette, animation: &mut Animation, bvh: Option<&BvhInfo>, joint_count: usize) {
    let mut info = aurora_i18n::tr!(
        "import-animation-info",
        duration = format!("{:.3}", animation.duration),
        joints = joint_count
    );
    if let Some(bvh) = bvh.filter(|bvh| bvh.frame_time > 0.0) {
        info = aurora_i18n::tr!(
            "import-animation-info-fps",
            info = info,
            rate = format!("{:.0}", 1.0 / bvh.frame_time)
        );
    }
    card(ui, p, aurora_i18n::tr!("import-card-playback"), &info, |ui| {
        row(
            ui,
            p,
            aurora_i18n::tr!("import-priority"),
            aurora_i18n::tr!("import-priority-help"),
            |ui| priority_ladder(ui, p, &mut animation.base_priority),
        );
        ui.add_space(4.0);
        let loop_note = if animation.looping {
            aurora_i18n::tr!(
                "import-loop-repeats",
                start = format!("{:.2}", animation.loop_in),
                end = format!("{:.2}", animation.loop_out)
            )
        } else {
            aurora_i18n::tr!("import-loop-once").to_owned()
        };
        row(ui, p, aurora_i18n::tr!("import-loop"), &loop_note, |ui| {
            widgets::switch(ui, p, &mut animation.looping);
        });
        ui.add_space(8.0);
        times(ui, p, animation, bvh);
        ui.add_space(10.0);
        egui::Frame::new()
            .fill(p.raised)
            .corner_radius(ui.visuals().widgets.inactive.corner_radius)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (glyph, _) = ui.allocate_exact_size(Vec2::splat(15.0), egui::Sense::hover());
                    super::studio::paint_icon(ui, "hand-click", glyph, p.violet_pale);
                    ui.add(
                        egui::Label::new(
                            RichText::new(aurora_i18n::tr!("import-playback-drag-hint"))
                                .size(12.0)
                                .color(p.violet_pale),
                        )
                        .wrap(),
                    );
                });
            });
    });
}

/// The seven priorities side by side, the chosen one lit: Second Life's
/// 0 to 6 (LLKeyframeMotion's priorities; 6 is the highest an upload may
/// ask for).
fn priority_ladder(ui: &mut egui::Ui, p: &Palette, priority: &mut i32) {
    let gap = 3.0;
    let pad = 3.0;
    let cell = ((ui.available_width() - 2.0 * pad - 6.0 * gap) / 7.0).clamp(22.0, 30.0);
    let size = Vec2::new(2.0 * pad + 7.0 * cell + 6.0 * gap, 28.0 + 2.0 * pad);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(rect, radius, p.field);
    for value in 0..=6 {
        let left = rect.left() + pad + value as f32 * (cell + gap);
        let cell_rect = egui::Rect::from_min_size(egui::pos2(left, rect.top() + pad), Vec2::new(cell, 28.0));
        let label = aurora_i18n::tr!("import-priority-value", value = value);
        let response = ui
            .interact(cell_rect, ui.scope_id().with(("priority_cell", value)), egui::Sense::click())
            .on_hover_text(&label);
        if response.clicked() {
            *priority = value;
        }
        let chosen = *priority == value;
        // a screen reader hears each cell as a choice of the set, with its
        // priority and whether it is the one chosen (`widgets::radio`'s role)
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, chosen, &label));
        // the shared choice switch's parts (coherence mockup, board 3)
        if chosen {
            ui.painter().rect_filled(cell_rect, radius, p.raised);
        } else if response.hovered() {
            ui.painter().rect_filled(cell_rect, radius, p.raised.gamma_multiply(0.45));
        }
        let ink = if chosen || response.hovered() { p.ink } else { p.muted };
        ui.painter().text(
            cell_rect.center(),
            egui::Align2::CENTER_CENTER,
            value.to_string(),
            egui::FontId::new(12.5, crate::ui::fonts::semibold(ui.ctx())),
            ink,
        );
    }
}

/// The four exact times, two by two (coherence mockup, board 3): the loop's
/// ends (dimmed while it plays once) and the ramps, each a label and its
/// value typed in seconds; the loop's ends snap to the file's frames and say
/// their frame and percent on hover.
fn times(ui: &mut egui::Ui, p: &Palette, animation: &mut Animation, bvh: Option<&BvhInfo>) {
    let gap = 18.0;
    let width = ((ui.available_width() - gap) / 2.0).floor();
    let frame = bvh.map(|bvh| bvh.frame_time).filter(|time| *time > 0.0);
    let duration = animation.duration.max(0.0);
    let fade_limit = if animation.looping {
        super::super::animation::MAX_LOOP_FADE_INPUT
    } else {
        duration
    };
    let looping = animation.looping;
    let fields: [(&str, &mut f32, f32, bool, bool); 4] = [
        (aurora_i18n::tr!("import-loop-in"), &mut animation.loop_in, duration, looping, true),
        (
            aurora_i18n::tr!("import-loop-out"),
            &mut animation.loop_out,
            duration,
            looping,
            true,
        ),
        (aurora_i18n::tr!("import-ease-in"), &mut animation.ease_in, fade_limit, true, false),
        (
            aurora_i18n::tr!("import-ease-out"),
            &mut animation.ease_out,
            fade_limit,
            true,
            false,
        ),
    ];
    let mut fields = fields.into_iter();
    for _ in 0..2 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (label, value, limit, enabled, point) in fields.by_ref().take(2) {
                ui.allocate_ui_with_layout(Vec2::new(width, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(width);
                    let ink = if enabled { p.muted } else { p.muted.gamma_multiply(0.6) };
                    ui.label(RichText::new(label).size(12.0).color(ink));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            let response = ui.add_sized(
                                Vec2::new(96.0, 26.0),
                                egui::DragValue::new(value)
                                    .range(0.0..=limit)
                                    .clamp_existing_to_range(!looping || point)
                                    .suffix(" s")
                                    .speed(frame.unwrap_or(0.01))
                                    .fixed_decimals(3),
                            );
                            if point
                                && response.changed()
                                && let Some(frame) = frame
                            {
                                *value = (*value / frame).round() * frame;
                            }
                            if point {
                                let percent = if duration > 0.0 { *value / duration * 100.0 } else { 0.0 };
                                let at = match frame {
                                    Some(frame) => aurora_i18n::tr!(
                                        "import-loop-point-frame",
                                        frame = (*value / frame).round() as usize,
                                        percent = format!("{percent:.1}")
                                    ),
                                    None => aurora_i18n::tr!("import-loop-point-percent", percent = format!("{percent:.1}")),
                                };
                                response.on_hover_text(at);
                            }
                        });
                    });
                });
            }
        });
    }
    drop(fields);
    animation.loop_out = animation.loop_out.max(animation.loop_in);
}

// ----------------------------------------------------------------- checks --

/// "Checked for you": each check that applies, with its fix and "Leave it";
/// the ones answered, in green (fixed) or grey (left), with Undo; then what
/// the window set on its own. Between the summary and the type's cards.
pub(super) fn checks_card(
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &mut Entry,
    sound_limit: u32,
    prices: &Prices,
    prefs: &Preferences,
    actions: &mut Vec<Action>,
    demo_analyzing: bool,
) {
    use crate::imports::checks;
    let detected = checks::detect(entry, sound_limit, prices);
    checks::forget_reverted(entry, &detected);
    let open: Vec<_> = detected
        .iter()
        .filter(|check| !entry.checks.answered(check.kind))
        .copied()
        .collect();
    let chips = checks::chips(entry);
    let answered: Vec<(checks::Kind, bool)> = entry
        .checks
        .fixed
        .iter()
        .map(|(kind, _)| (*kind, true))
        .chain(entry.checks.skipped.iter().map(|kind| (*kind, false)))
        .collect();
    // a mesh whose shape is still being made: the bad triangles and the
    // price wait for it (human request, 2026-12-07)
    let analyzing = demo_analyzing && matches!(entry.source, Some(Source::Mesh(_))) || shaping(entry);
    let progress = match &entry.source {
        Some(Source::Mesh(draft)) => draft.progress.load(std::sync::atomic::Ordering::Relaxed),
        _ => 0,
    };
    let note = if !open.is_empty() {
        aurora_i18n::tr!("import-checks-open", count = open.len())
    } else if analyzing {
        aurora_i18n::tr!("import-checks-checking").to_owned()
    } else {
        aurora_i18n::tr!("import-checks-all-good").to_owned()
    };
    let mut fix = None;
    let mut skip = None;
    let mut undo = None;
    // the check when all is well; while tips wait, each tip carries its own
    // triangle, so the title has none (human request, 2026-12-07)
    let mark = (open.is_empty() && !analyzing).then_some(("circle-check-filled", p.success));
    super::mesh_panel::card_marked(ui, p, mark, aurora_i18n::tr!("import-checks"), &note, |ui| {
        // one list of rows, as the levels' and the AO's (human request,
        // 2026-12-07: stacked bordered banners read as alarms): what is being
        // checked, then the tips waiting, then those answered, folded into
        // one quiet group of single lines
        ui.spacing_mut().item_spacing.y = 5.0;
        if analyzing {
            analyzing_row(ui, p, progress);
        }
        for check in &open {
            let (head, detail, action) = words(check);
            open_tip(ui, p, &head, &detail, |ui| {
                // the answer to the warning wears its colour; leaving it is
                // words alone (human pick, round 14 board 3 "B", 2026-12-14:
                // two grey buttons on the amber face could not be told apart)
                if tip_fix_button(ui, p, &action).clicked() {
                    fix = Some(*check);
                }
                // what holds the price back cannot be left as it is
                if !check.kind.blocks() && tip_text_button(ui, p, aurora_i18n::tr!("import-check-leave")).clicked() {
                    skip = Some(check.kind);
                }
            });
        }
        if !answered.is_empty() {
            settled_group(ui, p, |ui| {
                for (kind, fixed) in &answered {
                    let (head, detail) = if *fixed {
                        done_words(*kind)
                    } else {
                        (left_words(*kind), String::new())
                    };
                    if settled_row(ui, p, *kind, *fixed, &head, &detail) {
                        undo = Some(*kind);
                    }
                }
            });
        }
        if open.is_empty() && answered.is_empty() && !analyzing {
            // the header's check already says it: the sentence alone
            ui.label(RichText::new(aurora_i18n::tr!("import-checks-nothing")).color(p.muted));
        }
        if !chips.is_empty() {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for text in &chips {
                    chip(ui, p, text);
                }
            });
        }
    });
    if let Some(check) = fix {
        checks::fix(entry, check, prefs.limit_texture_size, actions);
    }
    if let Some(kind) = skip {
        entry.checks.skipped.push(kind);
    }
    if let Some(kind) = undo {
        checks::undo(entry, kind, prefs.limit_texture_size, actions);
    }
}

/// The face of a row in the checks card: the levels' rows' face.
fn check_face(p: &Palette) -> egui::Color32 {
    p.bar.lerp_to_gamma(p.raised, 0.78)
}

/// While a mesh's shape is made: a spinner, what waits for it, and how far
/// it is when the worker says.
/// A mesh whose shape (its levels, its collision shape) is still being
/// made, for its preview or for its price: "Checked for you" says so with
/// its progress, the one spinner of that work (one spinner per job, human
/// request, round 14 grid test).
pub(super) fn shaping(entry: &Entry) -> bool {
    matches!(&entry.source, Some(Source::Mesh(draft))
        if draft.prepared.is_none() && (draft.pending.is_some() || entry.preview_pending || entry.preview_not_before.is_some()))
}

fn analyzing_row(ui: &mut egui::Ui, p: &Palette, progress: u32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 44.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, check_face(p));
    let spin = egui::Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(16.0));
    egui::Spinner::new().size(16.0).color(p.violet_light).paint_at(ui, spin);
    let left = rect.left() + 38.0;
    let right = rect.right() - 12.0;
    let percent = (progress > 0).then(|| {
        ui.painter().text(
            egui::pos2(right, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            format!("{progress} %"),
            egui::FontId::proportional(12.5),
            p.muted,
        )
    });
    let room = percent.map_or(right, |r| r.left() - 10.0) - left;
    let head = egui::FontId::new(13.5, crate::ui::fonts::semibold(ui.ctx()));
    widgets::paint_elided(
        ui,
        aurora_i18n::tr!("import-check-analyzing"),
        egui::pos2(left, rect.center().y - 8.0),
        room,
        head,
        p.ink,
    );
    widgets::paint_elided(
        ui,
        aurora_i18n::tr!("import-check-analyzing-detail"),
        egui::pos2(left, rect.center().y + 9.0),
        room,
        egui::FontId::proportional(12.0),
        p.muted,
    );
}

/// A tip waiting for an answer: a row with its own face, faintly amber,
/// its triangle, its words and its fix; no border.
fn open_tip(ui: &mut egui::Ui, p: &Palette, head: &str, detail: &str, buttons: impl FnMut(&mut egui::Ui)) {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(tip_face(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            tip_row(
                ui,
                p,
                egui::Id::unique(("import_tip", head)),
                "alert-triangle-filled",
                p.warn,
                head,
                detail,
                buttons,
            );
        });
}

/// The face of a tip waiting for an answer: the rows' face, faintly amber.
fn tip_face(p: &Palette) -> egui::Color32 {
    check_face(p).lerp_to_gamma(p.warn, 0.07)
}

/// A tip's fix: the shared button in a wash of amber, on the tip's amber
/// face (it takes the buttons' light border in high contrast).
fn tip_fix_button(ui: &mut egui::Ui, p: &Palette, label: &str) -> egui::Response {
    crate::ui::widgets::action_button(
        ui,
        p,
        "check",
        label,
        crate::ui::widgets::ActionKind::SoftCaution,
        Vec2::new(0.0, 26.0),
    )
}

/// Leaving a tip as it is: words alone, lit on hover.
pub(super) fn tip_text_button(ui: &mut egui::Ui, p: &Palette, label: &str) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let width = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), p.muted).size().x;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width + 16.0, 26.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = if response.hovered() { p.ink } else { p.muted };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, label, font, color);
    response
}

/// The tips answered, as one group: single lines in a recess of the card
/// (`recess`, no longer the near-black field: human request, round 14 grid
/// test), each lifted back to the card's own face, thin gaps between them.
fn settled_group(ui: &mut egui::Ui, p: &Palette, rows: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(recess(p, card_face(p)))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.set_width(width - 6.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            rows(ui);
        });
}

/// One answered tip on one line: its check (green when fixed, muted when
/// left), its head, its detail beside it (the whole line on hover when cut)
/// and Undo. Returns whether Undo was pressed.
fn settled_row(ui: &mut egui::Ui, p: &Palette, kind: crate::imports::checks::Kind, fixed: bool, head: &str, detail: &str) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), egui::Sense::hover());
    let small = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(
        rect,
        small,
        // lifted back to the card's face in its recess, the button face on
        // hover
        if response.hovered() { p.raised } else { card_face(p) },
    );
    let y = rect.center().y;
    widgets::paint_glyph(
        ui.painter(),
        "circle-check-filled",
        egui::pos2(rect.left() + 17.0, y),
        15.0,
        if fixed { p.success } else { p.muted },
    );
    // Undo at the right end, as wide as its word
    let mut pressed = false;
    let undo_area = egui::Rect::from_min_max(egui::pos2(rect.right() - 120.0, rect.top()), rect.max - Vec2::new(4.0, 0.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            // the check's kind, not its words, names the Undo: two rows
            // may read alike in some language
            .id_salt(("import_settled_undo", kind))
            .max_rect(undo_area)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    if tool_button(&mut child, p, aurora_i18n::tr!("import-check-undo"), true).clicked() {
        pressed = true;
    }
    let text_right = child.min_rect().left() - 10.0;
    let left = rect.left() + 34.0;
    let head_font = egui::FontId::proportional(13.0);
    let head_galley = widgets::elided_galley(ui, RichText::new(head).font(head_font).color(p.ink), (text_right - left).max(20.0));
    let head_width = head_galley.size().x;
    let mut cut = head_width >= text_right - left - 1.0;
    widgets::paint_row_text(ui.painter(), head_galley, left, y, if fixed { p.ink } else { p.muted });
    let detail_left = left + head_width + 8.0;
    if !detail.is_empty() && detail_left + 30.0 < text_right {
        cut |= widgets::paint_elided(
            ui,
            detail,
            egui::pos2(detail_left, y),
            text_right - detail_left,
            egui::FontId::proportional(12.0),
            p.muted,
        );
    } else if !detail.is_empty() {
        cut = true;
    }
    if cut {
        let whole = if detail.is_empty() {
            head.to_owned()
        } else {
            format!("{head}\n{detail}")
        };
        response.on_hover_text(whole);
    }
    pressed
}

/// The least width the words of a tip keep beside its buttons; narrower,
/// the buttons go under them.
const TIP_WORDS: f32 = 180.0;

/// The inside of a tip: its icon, a bold head over a line of detail, and
/// its buttons on the right, all on one centre line (human request,
/// 2026-12-05: laid out by hand, as egui's rows set their first item at
/// the top of a taller row). The buttons are measured once, laid out unseen
/// the first time (so that the tip's height is right from its first frame:
/// the settings column keeps a card's place by it), then on each frame
/// before; when the words would be too narrow beside them, they go under
/// them.
#[allow(clippy::too_many_arguments)]
pub(super) fn tip_row(
    ui: &mut egui::Ui,
    p: &Palette,
    id: egui::Id,
    icon: &str,
    accent: egui::Color32,
    head: &str,
    detail: &str,
    mut buttons: impl FnMut(&mut egui::Ui),
) {
    const ICON: f32 = 16.0;
    const GAP: f32 = 10.0;
    const BUTTONS: f32 = 26.0;
    let width = ui.available_width();
    let key = id.with("buttons_width");
    let buttons_width = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or_else(|| {
        let mut unseen = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id.with("buttons_measure"))
                .max_rect(ui.available_rect_before_wrap())
                .layout(egui::Layout::right_to_left(egui::Align::Center))
                .invisible(),
        );
        buttons(&mut unseen);
        unseen.min_rect().width()
    });
    let room = width - ICON - GAP;
    let beside = room - buttons_width - GAP >= TIP_WORDS;
    let text_width = if beside { room - buttons_width - GAP } else { room };
    // the head semibold, the detail at 12 px: the type of the card headers
    // and of the analysing row (human request, 2026-12-07)
    let head = ui.painter().layout(
        head.to_owned(),
        egui::FontId::new(13.5, crate::ui::fonts::semibold(ui.ctx())),
        p.ink,
        text_width,
    );
    let detail = (!detail.is_empty()).then(|| {
        ui.painter()
            .layout(detail.to_owned(), egui::FontId::proportional(12.0), p.muted, text_width)
    });
    let head_line = head.rows.first().map_or(head.size().y, |row| row.height());
    let text_height = head.size().y + detail.as_ref().map_or(0.0, |d| 2.0 + d.size().y);
    let height = if beside { text_height.max(BUTTONS) } else { text_height };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let centre = rect.center().y;
    // Beside its buttons the icon sits on the row's centre line; stacked,
    // on the head's first line, so it does not float beside the words.
    let icon_y = if beside { centre } else { rect.top() + head_line * 0.5 };
    super::studio::paint_icon(
        ui,
        icon,
        egui::Rect::from_center_size(egui::pos2(rect.left() + ICON * 0.5, icon_y), Vec2::splat(ICON)),
        accent,
    );
    let text_left = rect.left() + ICON + GAP;
    let top = centre - text_height * 0.5;
    let head_height = head.size().y;
    ui.painter().galley(egui::pos2(text_left, top), head, p.ink);
    if let Some(detail) = detail {
        ui.painter().galley(egui::pos2(text_left, top + head_height + 2.0), detail, p.muted);
    }
    // Stacked, the buttons start under the words, on their left edge, the
    // fix first (human request, 2026-12-06: right-aligned under a narrow
    // tip they left a hole on the left).
    let (area, layout) = if beside {
        (
            egui::Rect::from_min_max(egui::pos2(text_left + text_width + GAP, rect.top()), rect.max),
            egui::Layout::right_to_left(egui::Align::Center),
        )
    } else {
        ui.add_space(6.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(width, BUTTONS + 2.0), egui::Sense::hover());
        (
            egui::Rect::from_min_max(egui::pos2(text_left, row.top()), row.max),
            egui::Layout::left_to_right(egui::Align::Center),
        )
    };
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt(id.with("buttons")).max_rect(area).layout(layout));
    buttons(&mut row);
    let measured = row.min_rect().width();
    if (measured - buttons_width).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, measured));
        ui.ctx().request_repaint();
    }
}

/// A "set for you" line: a small pill with a check.
fn chip(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), p.ink);
    let size = Vec2::new(galley.size().x + 32.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.field);
    let icon = egui::Rect::from_center_size(egui::pos2(rect.left() + 13.0, rect.center().y), Vec2::splat(12.0));
    super::studio::paint_icon(ui, "check", icon, p.violet_light);
    ui.painter().galley(
        egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y * 0.5),
        galley,
        p.ink,
    );
    response.on_hover_text(aurora_i18n::tr!("import-set-help"));
}

/// A check's head, detail and fix button.
fn words(check: &crate::imports::checks::Check) -> (String, String, String) {
    use crate::imports::checks::Kind;
    let seconds = format!("{:.2}", check.value);
    match check.kind {
        Kind::NoPhysics => (
            aurora_i18n::tr!("import-check-physics").into(),
            aurora_i18n::tr!("import-check-physics-detail").into(),
            aurora_i18n::tr!("import-check-physics-fix").into(),
        ),
        Kind::LargeTexture => (
            aurora_i18n::tr!("import-check-large").into(),
            aurora_i18n::tr!("import-check-large-detail", saved = check.value as i32),
            aurora_i18n::tr!("import-check-large-fix").into(),
        ),
        Kind::BlendWithoutAlpha => (
            aurora_i18n::tr!("import-check-blend").into(),
            aurora_i18n::tr!("import-check-blend-detail").into(),
            aurora_i18n::tr!("import-check-blend-fix").into(),
        ),
        Kind::SilenceStart => (
            aurora_i18n::tr!("import-check-silence-start").into(),
            aurora_i18n::tr!("import-check-silence-start-detail", seconds = seconds),
            aurora_i18n::tr!("import-check-silence-fix").into(),
        ),
        Kind::SilenceEnd => (
            aurora_i18n::tr!("import-check-silence-end").into(),
            aurora_i18n::tr!("import-check-silence-end-detail", seconds = seconds),
            aurora_i18n::tr!("import-check-silence-fix").into(),
        ),
        Kind::TooLong => (
            aurora_i18n::tr!("import-check-too-long").into(),
            aurora_i18n::tr!("import-check-too-long-detail", limit = check.value as i32),
            aurora_i18n::tr!("import-check-too-long-fix").into(),
        ),
        Kind::LooksLikeLoop => (
            aurora_i18n::tr!("import-check-loop").into(),
            aurora_i18n::tr!("import-check-loop-detail").into(),
            aurora_i18n::tr!("import-check-loop-fix").into(),
        ),
        Kind::BadCollision => (
            aurora_i18n::tr!("import-check-bad-collision").into(),
            aurora_i18n::tr!("import-check-bad-collision-detail", count = check.value as i64),
            aurora_i18n::tr!("import-check-bad-collision-fix").into(),
        ),
        Kind::JointPositions => (
            aurora_i18n::tr!("import-check-joints", count = check.value as i64),
            aurora_i18n::tr!("import-check-joints-detail").into(),
            aurora_i18n::tr!("import-check-joints-fix").into(),
        ),
    }
}

/// A fixed check's head and detail.
fn done_words(kind: crate::imports::checks::Kind) -> (String, String) {
    use crate::imports::checks::Kind;
    let (head, detail) = match kind {
        // the land impact card asks for and shows the new figures
        Kind::NoPhysics => (aurora_i18n::tr!("import-check-physics-done"), ""),
        Kind::JointPositions => (aurora_i18n::tr!("import-check-joints-done"), ""),
        Kind::LargeTexture => (aurora_i18n::tr!("import-check-large-done"), ""),
        Kind::BlendWithoutAlpha => (aurora_i18n::tr!("import-check-blend-done"), ""),
        // each end its own words: both can be trimmed, each with its Undo
        Kind::SilenceStart => (
            aurora_i18n::tr!("import-check-silence-start-done"),
            aurora_i18n::tr!("import-check-silence-done-detail"),
        ),
        Kind::SilenceEnd => (
            aurora_i18n::tr!("import-check-silence-end-done"),
            aurora_i18n::tr!("import-check-silence-done-detail"),
        ),
        Kind::TooLong => (aurora_i18n::tr!("import-check-too-long-done"), ""),
        Kind::LooksLikeLoop => (
            aurora_i18n::tr!("import-check-loop-done"),
            aurora_i18n::tr!("import-check-loop-done-detail"),
        ),
        Kind::BadCollision => (
            aurora_i18n::tr!("import-check-bad-collision-done"),
            aurora_i18n::tr!("import-check-bad-collision-done-detail"),
        ),
    };
    (head.to_owned(), detail.to_owned())
}

/// A check left as it is: its head, said as a fact.
fn left_words(kind: crate::imports::checks::Kind) -> String {
    use crate::imports::checks::Kind;
    let head = match kind {
        Kind::NoPhysics => aurora_i18n::tr!("import-check-physics"),
        Kind::LargeTexture => aurora_i18n::tr!("import-check-large"),
        Kind::BlendWithoutAlpha => aurora_i18n::tr!("import-check-blend"),
        Kind::SilenceStart => aurora_i18n::tr!("import-check-silence-start"),
        Kind::SilenceEnd => aurora_i18n::tr!("import-check-silence-end"),
        Kind::TooLong => aurora_i18n::tr!("import-check-too-long"),
        Kind::LooksLikeLoop => aurora_i18n::tr!("import-check-loop"),
        Kind::BadCollision => aurora_i18n::tr!("import-check-bad-collision"),
        Kind::JointPositions => aurora_i18n::tr!("import-check-joints-left"),
    };
    aurora_i18n::tr!("import-check-left", head = head)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The try band's surfaces take the light border of high contrast, and
    /// no line otherwise.
    #[test]
    fn painted_surfaces_take_the_high_contrast_border() {
        for high_contrast in [false, true] {
            let mut p = crate::theme::Theme::default().palette();
            p.high_contrast = high_contrast;
            let ctx = egui::Context::default();
            let output = ctx.run_ui(Default::default(), |ui| {
                paint_surface(
                    ui,
                    &p,
                    egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(80.0, 30.0)),
                    card_face(&p),
                );
            });
            let stroke = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) => Some(rect.stroke),
                _ => None,
            });
            crate::ui::login::test_output(output);
            let stroke = stroke.expect("the surface");
            assert_eq!(stroke.width > 0.0, high_contrast, "high contrast: {high_contrast}");
            if high_contrast {
                assert_eq!(stroke.color, p.muted_dim);
            }
        }
    }
}
