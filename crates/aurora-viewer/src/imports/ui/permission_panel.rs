//! Five independent rights per import type, then the options common to
//! every type.
use super::*;
use crate::ui::widgets::{TrackFace, TrackLit};

/// The import window's Settings: the rights without their notes, which the
/// inventory's Default Permissions window keeps (human request, 2026-11-25).
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences) {
    rights(ui, p, prefs, false);
    ui.add_space(14.0);
    widgets::section_header(ui, p, "adjustments-filled", aurora_i18n::tr!("import-other-options"));
    checkbox(ui, p, &mut prefs.show_payment, aurora_i18n::tr!("import-show-payment"));
    checkbox(
        ui,
        p,
        &mut prefs.quick_free_full_size,
        aurora_i18n::tr!("import-quick-free-full-size"),
    )
    .on_hover_text(aurora_i18n::tr!("import-quick-free-full-size-help"));
    checkbox(ui, p, &mut prefs.quick_preview, aurora_i18n::tr!("import-quick-preview"))
        .on_hover_text(aurora_i18n::tr!("import-quick-preview-help"));
}

pub(crate) fn defaults(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences) {
    rights(ui, p, prefs, true);
}

/// The rights of each type, with their `notes` (how they are saved, why
/// Transfer is forced) or without.
fn rights(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences, notes: bool) {
    widgets::section_header(ui, p, "shield-lock-filled", aurora_i18n::tr!("import-permissions"));
    if notes {
        ui.label(
            RichText::new(aurora_i18n::tr!("import-permissions-basic-help"))
                .small()
                .color(p.muted),
        );
    }
    ui.add_space(10.0);
    let columns = [
        (64.0, aurora_i18n::tr!("common-modify"), aurora_i18n::tr!("common-modify")),
        (64.0, aurora_i18n::tr!("common-copy-2"), aurora_i18n::tr!("common-copy-2")),
        (70.0, aurora_i18n::tr!("common-transfer"), aurora_i18n::tr!("common-transfer")),
        (
            72.0,
            aurora_i18n::tr!("import-permissions-group"),
            aurora_i18n::tr!("import-share-group"),
        ),
        (
            80.0,
            aurora_i18n::tr!("import-permissions-everyone"),
            aurora_i18n::tr!("import-everyone-copy"),
        ),
    ];
    egui::Grid::new("import_permissions_by_type")
        .num_columns(6)
        .spacing(Vec2::new(10.0, 6.0))
        .show(ui, |ui| {
            ui.label(RichText::new(aurora_i18n::tr!("import-permissions-type")).strong());
            for (width, label, help) in columns {
                cell(ui, width, |ui| {
                    ui.label(RichText::new(label).strong()).on_hover_text(help);
                });
            }
            ui.end_row();
            for (kind, choice, icon) in [
                (Kind::Texture, Choice::Texture, "photo-filled"),
                (Kind::Sound, Choice::Sound, "file-music-filled"),
                (Kind::Animation, Choice::Animation, "run"),
                (Kind::Mesh, Choice::Mesh, "cube-3d-sphere"),
                (Kind::Material, Choice::Material, "droplet-filled"),
            ] {
                ui.allocate_ui_with_layout(Vec2::new(150.0, 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(150.0);
                    widgets::glyph(ui, icon, p.violet_light, 18.0);
                    ui.label(choice.label());
                });
                let before = rights_of(prefs, kind);
                let mut values = before;
                for (index, value) in values.iter_mut().enumerate() {
                    let (width, _, help) = columns[index];
                    cell(ui, width, |ui| {
                        let response = ui
                            .add_enabled_ui(index != 2 || before[1], |ui| checkbox(ui, p, value, "").on_hover_text(help))
                            .inner;
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(egui::Id::unique(("import_permission", kind, index)), response.rect));
                    });
                }
                set_rights(prefs, kind, before, values);
                ui.end_row();
            }
        });
    if notes {
        ui.add_space(8.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("import-permissions-fair-use"))
                .small()
                .color(p.muted),
        );
    }
}

fn cell(ui: &mut egui::Ui, width: f32, body: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(width, 32.0), egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.set_width(width);
        ui.add_space(4.0);
        body(ui);
    });
}

/// A type's five rights, in the columns' order: Modify, Copy, Transfer,
/// Share with group, Everyone copy (the last two fall back to the shared
/// choice until a type has its own).
fn rights_of(prefs: &Preferences, kind: Kind) -> [bool; 5] {
    let row = prefs.next_owner_for(kind);
    [
        row.modify,
        row.copy,
        row.transfer,
        row.share_group.unwrap_or(prefs.share_group),
        row.everyone_copy.unwrap_or(prefs.everyone_copy),
    ]
}

/// Saves a type's rights after a click: Transfer stays on while Copy is
/// off, and the sharing columns become the type's own once they differ from
/// the shared choice.
fn set_rights(prefs: &mut Preferences, kind: Kind, before: [bool; 5], values: [bool; 5]) {
    if values == before {
        return;
    }
    let mut row = prefs.next_owner_for(kind);
    let old = row;
    row.modify = values[0];
    row.copy = values[1];
    row.transfer = values[2] || !values[1];
    if values[3] != row.share_group.unwrap_or(prefs.share_group) {
        row.share_group = Some(values[3]);
    }
    if values[4] != row.everyone_copy.unwrap_or(prefs.everyone_copy) {
        row.everyone_copy = Some(values[4]);
    }
    if row != old {
        prefs.permissions_by_type.set(kind, row);
    }
}

/// The import window's Settings page (human design, 2026-12-05, version A
/// of its mockup): the next owner's rights in one card, then the window's
/// layout, the images and the payments, each a card of rows.
pub(super) fn page(ui: &mut egui::Ui, p: &Palette, imports: &mut Imports, prefs: &mut Preferences, busy: bool) {
    ui.add_enabled_ui(!busy, |ui| {
        card(
            ui,
            p,
            aurora_i18n::tr!("import-settings-rights-title"),
            aurora_i18n::tr!("import-settings-rights-help"),
            |ui| matrix(ui, p, prefs),
        );
    });
    card(
        ui,
        p,
        aurora_i18n::tr!("import-settings-layout-title"),
        aurora_i18n::tr!("import-settings-layout-help"),
        |ui| layout_choice(ui, p, prefs),
    );
    ui.add_enabled_ui(!busy, |ui| {
        card(
            ui,
            p,
            aurora_i18n::tr!("import-settings-images-title"),
            aurora_i18n::tr!("import-settings-images-help"),
            |ui| {
                let old = prefs.limit_texture_size;
                super::type_cards::row_face(
                    ui,
                    p,
                    "arrows-maximize",
                    aurora_i18n::tr!("import-image-size-limit"),
                    aurora_i18n::tr!("import-settings-image-size-help"),
                    false,
                    true,
                    egui::Sense::hover(),
                    |ui| {
                        let words = [1024, 2048].map(|size| aurora_i18n::tr!("import-image-size-pixels", size = size));
                        let tip = aurora_i18n::tr!("import-image-size-global-help");
                        let cells = [
                            (TrackFace::Letter(words[0].as_str()), "", tip),
                            (TrackFace::Letter(words[1].as_str()), "", tip),
                        ];
                        let chosen = usize::from(!prefs.limit_texture_size);
                        if let Some(picked) = widgets::icon_track(
                            ui,
                            p,
                            "import_settings_image_size",
                            Vec2::new(68.0, 24.0),
                            chosen,
                            TrackLit::Quiet,
                            &cells,
                        ) {
                            prefs.limit_texture_size = picked == 0;
                        }
                    },
                );
                if old != prefs.limit_texture_size {
                    imports.sync_image_limits(prefs);
                }
                ui.add_space(4.0);
                let free = super::type_cards::option_row(
                    ui,
                    p,
                    "photo-filled",
                    aurora_i18n::tr!("import-quick-free-full-size"),
                    aurora_i18n::tr!("import-settings-free-images-help"),
                    &mut prefs.quick_free_full_size,
                    true,
                );
                let _ = free;
                // the picture check before "Import textures" uploads (#5649),
                // whose typed window this one replaced
                ui.add_space(4.0);
                let _ = super::type_cards::option_row(
                    ui,
                    p,
                    "eye-filled",
                    aurora_i18n::tr!("import-quick-preview"),
                    aurora_i18n::tr!("import-settings-quick-preview-help"),
                    &mut prefs.quick_preview,
                    true,
                );
            },
        );
        card(
            ui,
            p,
            aurora_i18n::tr!("import-settings-payments-title"),
            aurora_i18n::tr!("import-settings-payments-help"),
            |ui| {
                let shown = super::type_cards::option_row(
                    ui,
                    p,
                    "receipt-filled",
                    aurora_i18n::tr!("import-show-payment"),
                    aurora_i18n::tr!("import-settings-show-payment-help"),
                    &mut prefs.show_payment,
                    true,
                );
                let _ = shown;
            },
        );
    });
}

/// A card of the Settings page: its face, the shared header (title, what it
/// holds beside it, coherence mockup board 3), then `body`.
fn card(ui: &mut egui::Ui, p: &Palette, title: &str, help: &str, body: impl FnOnce(&mut egui::Ui)) {
    let face = crate::imports::ui::type_cards::card_face(p);
    egui::Frame::new()
        .fill(face)
        .stroke(crate::imports::ui::type_cards::card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            super::type_cards::card_header(ui, p, title, help, None, None, None);
            ui.add_space(8.0);
            body(ui);
        });
    ui.add_space(10.0);
}

/// The width of each right's column, and the gap before the sharing ones.
const RIGHT_COLUMN: [f32; 5] = [58.0, 58.0, 58.0, 62.0, 62.0];
const SHARING_GAP: f32 = 12.0;
const MATRIX_ROW: f32 = 38.0;

/// The rights of every type in one table: a row per type, an icon over each
/// column, the sharing columns set apart; Transfer locked on while Copy is
/// off, saying why.
fn matrix(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences) {
    let rights = [
        (
            "pencil-filled",
            aurora_i18n::tr!("common-modify"),
            aurora_i18n::tr!("common-modify"),
        ),
        ("copy-filled", aurora_i18n::tr!("common-copy-2"), aurora_i18n::tr!("common-copy-2")),
        (
            "arrows-exchange",
            aurora_i18n::tr!("common-transfer"),
            aurora_i18n::tr!("common-transfer"),
        ),
        (
            "users-group",
            aurora_i18n::tr!("import-permissions-group"),
            aurora_i18n::tr!("import-share-group"),
        ),
        (
            "world-filled",
            aurora_i18n::tr!("import-permissions-everyone"),
            aurora_i18n::tr!("import-everyone-copy"),
        ),
    ];
    let width = ui.available_width();
    let columns: f32 = RIGHT_COLUMN.iter().sum::<f32>() + SHARING_GAP;
    let name_width = (width - columns).max(100.0);
    // each column's left edge
    let mut lefts = [0.0; 5];
    let mut x = name_width;
    for (index, left) in lefts.iter_mut().enumerate() {
        if index == 3 {
            x += SHARING_GAP;
        }
        *left = x;
        x += RIGHT_COLUMN[index];
    }
    let caps = egui::FontId::proportional(10.0);
    // the two groups of columns
    let (groups, _) = ui.allocate_exact_size(Vec2::new(width, 16.0), egui::Sense::hover());
    for (text, first, last) in [
        (aurora_i18n::tr!("import-settings-next-owner"), 0, 2),
        (aurora_i18n::tr!("import-permissions-sharing"), 3, 4),
    ] {
        let middle = groups.left() + (lefts[first] + lefts[last] + RIGHT_COLUMN[last]) * 0.5;
        ui.painter().text(
            egui::pos2(middle, groups.center().y),
            egui::Align2::CENTER_CENTER,
            text.to_uppercase(),
            caps.clone(),
            p.muted_dim,
        );
    }
    // an icon over each column, its name under it
    let (header, _) = ui.allocate_exact_size(Vec2::new(width, 40.0), egui::Sense::hover());
    for (index, (icon, label, help)) in rights.iter().enumerate() {
        let cell = egui::Rect::from_min_size(
            egui::pos2(header.left() + lefts[index], header.top()),
            Vec2::new(RIGHT_COLUMN[index], header.height()),
        );
        ui.interact(cell, ui.scope_id().with(("import_right_head", index)), egui::Sense::hover())
            .on_hover_text(*help);
        super::studio::paint_icon(
            ui,
            icon,
            egui::Rect::from_center_size(egui::pos2(cell.center().x, cell.top() + 9.0), Vec2::splat(14.0)),
            p.muted_dim,
        );
        let galley = ui
            .painter()
            .layout((*label).to_owned(), egui::FontId::proportional(11.0), p.muted, cell.width() + 6.0);
        let at = egui::pos2(cell.center().x - galley.size().x * 0.5, cell.top() + 20.0);
        ui.painter().galley(at, galley, p.muted);
    }
    ui.add_space(2.0);
    let lock = aurora_i18n::tr!("import-permissions-fair-use");
    for (row, (kind, choice, icon)) in [
        (Kind::Texture, Choice::Texture, "photo-filled"),
        (Kind::Sound, Choice::Sound, "file-music-filled"),
        (Kind::Animation, Choice::Animation, "run"),
        (Kind::Mesh, Choice::Mesh, "cube-3d-sphere"),
        (Kind::Material, Choice::Material, "droplet-filled"),
    ]
    .into_iter()
    .enumerate()
    {
        let (line, _) = ui.allocate_exact_size(Vec2::new(width, MATRIX_ROW), egui::Sense::hover());
        if row % 2 == 0 {
            ui.painter().rect_filled(
                line,
                ui.visuals().widgets.inactive.corner_radius,
                p.bar.lerp_to_gamma(p.raised, 0.72),
            );
        }
        let badge = egui::Rect::from_min_size(egui::pos2(line.left() + 6.0, line.center().y - 13.0), Vec2::splat(26.0));
        ui.painter()
            .rect_filled(badge, ui.visuals().widgets.inactive.corner_radius, p.field);
        super::studio::paint_icon(ui, icon, badge.shrink(6.0), p.violet_light);
        ui.painter()
            .with_clip_rect(egui::Rect::from_min_max(
                line.min,
                egui::pos2(line.left() + name_width, line.bottom()),
            ))
            .text(
                egui::pos2(badge.right() + 9.0, line.center().y),
                egui::Align2::LEFT_CENTER,
                choice.label(),
                egui::FontId::proportional(13.0),
                p.ink,
            );
        let before = rights_of(prefs, kind);
        let mut values = before;
        for (index, value) in values.iter_mut().enumerate() {
            let cell = egui::Rect::from_min_size(
                egui::pos2(line.left() + lefts[index], line.top()),
                Vec2::new(RIGHT_COLUMN[index], line.height()),
            );
            let mut cell_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("import_right", kind, index))
                    .max_rect(cell)
                    .layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            let locked = index == 2 && !before[1];
            let response = cell_ui
                .add_enabled_ui(!locked, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space((MATRIX_ROW - ui.spacing().interact_size.y) * 0.5);
                        checkbox(ui, p, value, "")
                    })
                    .inner
                })
                .inner;
            let response = if locked {
                response.on_disabled_hover_text(lock)
            } else {
                response.on_hover_text(rights[index].2)
            };
            ui.ctx()
                .data_mut(|data| data.insert_temp(egui::Id::unique(("import_permission", kind, index)), response.rect));
        }
        set_rights(prefs, kind, before, values);
        ui.add_space(2.0);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
        super::studio::paint_icon(ui, "info-circle-filled", mark.shrink(1.0), p.muted_dim);
        ui.label(RichText::new(lock).size(12.0).color(p.muted_dim));
    });
}

/// The window's layout, chosen from two small pictures of it: with the
/// preview column (the default) or without it, narrower.
fn layout_choice(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences) {
    let gap = 8.0;
    let width = ((ui.available_width() - gap) * 0.5).max(80.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (shown, title, note) in [
            (
                true,
                aurora_i18n::tr!("import-settings-with-preview"),
                aurora_i18n::tr!("import-settings-layout-default"),
            ),
            (
                false,
                aurora_i18n::tr!("import-settings-compact"),
                aurora_i18n::tr!("import-settings-layout-narrower"),
            ),
        ] {
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 100.0), egui::Sense::click());
            let chosen = prefs.show_preview == shown;
            let radius = ui.visuals().window_corner_radius;
            let face = if chosen {
                p.bar.lerp_to_gamma(p.violet, 0.14)
            } else if response.hovered() {
                p.bar.lerp_to_gamma(p.raised, 0.85)
            } else {
                p.bar.lerp_to_gamma(p.raised, 0.72)
            };
            ui.painter().rect_filled(rect, radius, face);
            if chosen {
                ui.painter()
                    .rect_stroke(rect, radius, egui::Stroke::new(1.5, p.violet_light), egui::StrokeKind::Inside);
            }
            // the picture: the window's columns as plain blocks
            let small = ui.visuals().widgets.inactive.corner_radius;
            let picture = egui::Rect::from_min_size(rect.min + Vec2::splat(10.0), Vec2::new(rect.width() - 20.0, 60.0));
            ui.painter().rect_filled(picture, small, p.field);
            let inner = picture.shrink(4.0);
            let mut blocks = vec![
                (0.22, aurora_i18n::tr!("import-settings-layout-queue"), false),
                (0.0, aurora_i18n::tr!("import-settings-layout-settings"), false),
            ];
            if shown {
                blocks.push((0.34, aurora_i18n::tr!("import-settings-layout-preview"), true));
            }
            let fixed: f32 = blocks.iter().map(|(share, ..)| share).sum();
            let room = inner.width() - 3.0 * (blocks.len() - 1) as f32;
            let mut x = inner.left();
            for (share, label, accent) in blocks {
                let w = if share > 0.0 { room * share } else { room * (1.0 - fixed) };
                let block = egui::Rect::from_min_size(egui::pos2(x, inner.top()), Vec2::new(w, inner.height()));
                let (fill, ink) = if accent {
                    (p.violet.gamma_multiply(0.3), p.violet_pale)
                } else {
                    (p.raised.gamma_multiply(0.6), p.muted_dim)
                };
                ui.painter().rect_filled(block, small, fill);
                ui.painter().with_clip_rect(block.intersect(ui.clip_rect())).text(
                    block.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(10.0),
                    ink,
                );
                x += w + 3.0;
            }
            let caption = rect.bottom() - 15.0;
            ui.painter().text(
                egui::pos2(rect.left() + 10.0, caption),
                egui::Align2::LEFT_CENTER,
                title,
                egui::FontId::proportional(12.5),
                if chosen { p.ink } else { p.muted },
            );
            ui.painter().text(
                egui::pos2(rect.right() - 10.0, caption),
                egui::Align2::RIGHT_CENTER,
                note,
                egui::FontId::proportional(11.0),
                p.muted_dim,
            );
            if response.clicked() {
                prefs.show_preview = shown;
            }
            #[cfg(test)]
            ui.ctx()
                .data_mut(|data| data.insert_temp(egui::Id::unique(("import_layout_choice", shown)), rect));
        }
    });
}
