//! A material's cards: its maps as tiles, its surface, the size its maps go
//! up at. Its preview is in the preview column.
use super::*;

/// A map tile's thumbnail.
const MAP_THUMB: f32 = 44.0;

/// A material's cards: its four maps, then its surface (transparency, the
/// factors, double sided). Its preview is in the preview column.
pub(super) fn cards(ui: &mut egui::Ui, p: &Palette, entry: &mut Entry, prefs: &Preferences, actions: &mut Vec<Action>) {
    use super::type_cards::{card, row};
    let id = entry.id;
    let Some(Source::Material { value, images }) = &mut entry.source else {
        return;
    };
    let old = value.clone();
    let old_maps = images.each_ref().map(|image| image.as_ref().map(|i| i.key));
    let old_limit = entry.image_size_limit;
    card(
        ui,
        p,
        aurora_i18n::tr!("import-card-maps"),
        aurora_i18n::tr!("import-card-maps-note"),
        |ui| {
            // one list, a row per map (coherence mockup, board 3)
            maps(ui, p, id, value, images, actions, &entry.material_previews, 1);
            ui.add_space(4.0);
            row(ui, p, aurora_i18n::tr!("import-image-size-limit"), "", |ui| {
                let label = |limit: ImageSizeLimit| match limit {
                    ImageSizeLimit::Default => {
                        aurora_i18n::tr!("import-image-size-inherit", size = limit.maximum(prefs.limit_texture_size))
                    }
                    limit => aurora_i18n::tr!("import-image-size-pixels", size = limit.maximum(prefs.limit_texture_size)),
                };
                // the AO's menu button, not a box (coherence mockup, board 3)
                let button = super::type_cards::menu_button(ui, p, Some("arrows-maximize"), &label(entry.image_size_limit))
                    .on_hover_text(aurora_i18n::tr!("import-image-size-options-help"));
                crate::ui::menu::dropdown(&button, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    ui.set_min_width(200.0);
                    for limit in [
                        ImageSizeLimit::Default,
                        ImageSizeLimit::Size512,
                        ImageSizeLimit::Size1024,
                        ImageSizeLimit::Size2048,
                    ] {
                        if crate::ui::menu::check(ui, p, "", &label(limit), entry.image_size_limit == limit, true) {
                            entry.image_size_limit = limit;
                        }
                    }
                });
            });
        },
    );
    card(ui, p, aurora_i18n::tr!("import-card-surface"), "", |ui| {
        row(ui, p, aurora_i18n::tr!("import-card-transparency"), "", |ui| {
            let modes = [
                aurora_assets::AlphaMode::Opaque,
                aurora_assets::AlphaMode::Mask,
                aurora_assets::AlphaMode::Blend,
            ];
            let mut index = modes.iter().position(|mode| *mode == value.alpha_mode).unwrap_or(0);
            let labels = modes.map(|mode| (alpha_name(mode), false));
            if widgets::segmented(ui, p, &mut index, &labels) {
                value.alpha_mode = modes[index];
            }
        });
        if value.alpha_mode == aurora_assets::AlphaMode::Mask {
            row(
                ui,
                p,
                aurora_i18n::tr!("import-alpha-cutoff-short"),
                aurora_i18n::tr!("import-alpha-cutoff"),
                |ui| {
                    ui.add_sized(
                        Vec2::new(60.0, 24.0),
                        egui::DragValue::new(&mut value.alpha_cutoff).range(0.0..=1.0).speed(0.01),
                    );
                },
            );
        }
        row(ui, p, aurora_i18n::tr!("import-base-color"), "", |ui| {
            ui.add_sized(
                Vec2::new(54.0, 24.0),
                egui::DragValue::new(&mut value.base_color_factor[3]).range(0.0..=1.0).speed(0.01),
            )
            .on_hover_text(aurora_i18n::tr!("common-alpha"));
            factor_swatch(ui, p, "base", &mut value.base_color_factor, true);
        });
        for (label, factor) in [
            (aurora_i18n::tr!("import-metallic"), &mut value.metallic_factor),
            (aurora_i18n::tr!("import-roughness"), &mut value.roughness_factor),
        ] {
            row(ui, p, label, "", |ui| {
                super::type_cards::bar_slider(ui, p, egui::Id::unique(("import_factor", id, label)), factor, 0.0..=1.0, 150.0);
            });
        }
        row(ui, p, aurora_i18n::tr!("import-emissive"), "", |ui| {
            factor_swatch(ui, p, "emission", &mut value.emissive_factor, false);
        });
        row(ui, p, aurora_i18n::tr!("import-double-sided"), "", |ui| {
            widgets::switch(ui, p, &mut value.double_sided);
        });
    });
    let maps_now = images.each_ref().map(|image| image.as_ref().map(|i| i.key));
    for (slot, old_map) in old_maps.iter().enumerate() {
        if *old_map != maps_now[slot] || maps::ids(&old)[slot] != maps::ids(value)[slot] {
            entry.material_map_requests[slot] = None;
        }
    }
    if old != *value || old_maps != maps_now {
        entry.preview_generation += 1;
    }
    if old_maps != maps_now {
        entry.model = None;
        entry.preview_error = None;
    }
    if old_limit != entry.image_size_limit {
        entry.sync_image_size(prefs.limit_texture_size);
    }
}

/// The four maps as tiles, `columns` to a row: a thumbnail (a click enlarges
/// it, an inventory texture can be dragged onto the tile), its name,
/// the file it comes from, and choose / inventory / remove.
pub(super) fn maps(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    material: &mut PbrMaterial,
    images: &mut [Option<LocalImage>; 4],
    actions: &mut Vec<Action>,
    previews: &[Option<(Uuid, egui::TextureHandle)>; 4],
    columns: usize,
) {
    let gap = 6.0;
    let width = ((ui.available_width() - gap * (columns as f32 - 1.0)) / columns as f32).max(160.0);
    for chunk in [0, 2, 3, 1].chunks(columns.max(1)) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &slot in chunk {
                ui.push_id(slot, |ui| {
                    let rect = map_tile(ui, p, id, slot, material, images, actions, previews, width);
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(egui::Id::unique(("material_card", id, slot)), rect));
                });
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}

fn map_tile(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    slot: usize,
    material: &mut PbrMaterial,
    images: &mut [Option<LocalImage>; 4],
    actions: &mut Vec<Action>,
    previews: &[Option<(Uuid, egui::TextureHandle)>; 4],
    width: f32,
) -> egui::Rect {
    let height = MAP_THUMB + 14.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let radius = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(rect, radius, p.bar.lerp_to_gamma(p.raised, 0.3));
    let mut tile = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(7.0))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut tile;
    let texture = previews[slot]
        .as_ref()
        .filter(|(key, _)| images[slot].as_ref().is_some_and(|image| image.key == *key))
        .map(|(_, texture)| texture);
    let picture = widgets::picture(ui, p, texture, Vec2::splat(MAP_THUMB), "photo-filled", "");
    if images[slot].as_ref().is_some_and(|image| image.asset.is_none()) {
        widgets::local_texture::paint(ui, p, picture.rect);
    }
    if texture.is_some() && picture.on_hover_text(aurora_i18n::tr!("import-preview-enlarge")).clicked() {
        actions.push(Action::Zoom(id, slot));
    }
    if let Some(target) = crate::ui::resource_drop::Target::hovered(ui, rect, false, true) {
        actions.push(Action::MapDrop(id, slot, target));
    }
    let present = images[slot].is_some() || maps::ids(material)[slot].is_some();
    let buttons = 3.0 * 24.0;
    let text_width = (ui.available_width() - buttons - 8.0).max(40.0);
    ui.allocate_ui_with_layout(Vec2::new(text_width, MAP_THUMB), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(text_width);
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(map_label(slot)).strong()).truncate());
        // a texture from inventory has no file: its pixels may not be here
        // yet, but it is set and goes up with the material
        let name = match &images[slot] {
            Some(image) => image.name.as_str(),
            None if present => aurora_i18n::tr!("import-map-from-inventory"),
            None => aurora_i18n::tr!("import-no-map"),
        };
        ui.add(egui::Label::new(RichText::new(name).size(12.0).color(if present { p.ink } else { p.muted })).truncate())
            .on_hover_text(name);
    });
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if widgets::icon_button(ui, p, "x", aurora_i18n::tr!("common-remove"), present) {
            images[slot] = None;
            maps::set(material, slot, None);
        }
        if widgets::icon_button(ui, p, "archive-filled", aurora_i18n::tr!("common-inventory"), true) {
            actions.push(Action::MapInventory(id, slot));
        }
        if widgets::icon_button(ui, p, "folder-open-filled", aurora_i18n::tr!("import-browse"), true) {
            actions.push(Action::MapFile(id, slot));
        }
    });
    rect
}
