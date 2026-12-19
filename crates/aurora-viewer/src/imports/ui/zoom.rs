//! A material map shown large, from the material card's map tiles. The
//! model itself has the window's full-height preview column.
use super::*;

pub(super) fn show(ctx: &egui::Context, p: &Palette, imports: &mut Imports, actions: &mut Vec<Action>) {
    if imports.demo_started
        && let Some(target) = ctx.data_mut(|data| data.get_temp::<(Uuid, usize)>(egui::Id::unique("import_demo_zoom")))
        && imports.entries.iter().any(|entry| entry.id == target.0)
    {
        ctx.data_mut(|data| data.remove_temp::<(Uuid, usize)>(egui::Id::unique("import_demo_zoom")));
        imports.preview_zoom = Some(target);
        ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("import_large_preview")));
    }
    // the loupe closes with the import window
    if !imports.open {
        imports.preview_zoom = None;
    }
    // One enlarged map at a time; changing/closing the loupe frees its GPU handle.
    for entry in &mut imports.entries {
        for slot in 0..entry.material_large_previews.len() {
            if imports.preview_zoom != Some((entry.id, slot)) {
                entry.material_large_previews[slot] = None;
                entry.material_large_failed[slot] = None;
            }
        }
    }
    let Some((id, slot)) = imports.preview_zoom.filter(|(_, slot)| *slot < 4) else {
        imports.preview_zoom = None;
        return;
    };
    let Some(entry) = imports.entries.iter_mut().find(|entry| entry.id == id) else {
        imports.preview_zoom = None;
        return;
    };
    let mut open = true;
    let mut window = Floater::new(
        "import_large_preview",
        aurora_i18n::tr!("import-preview-enlarged", name = entry.name.clone()),
        egui::pos2(180.0, 100.0),
        Vec2::new(760.0, 590.0),
    );
    window.min_size = Vec2::new(420.0, 360.0);
    window.show(ctx, p, &mut open, |ui| {
        // the map in exactly the room its label leaves
        let key = match &entry.source {
            Some(Source::Material { images, .. }) => images[slot].as_ref().map(|image| image.key),
            _ => None,
        };
        let preview = entry.material_large_previews[slot]
            .as_ref()
            .filter(|(stored, generation, _)| Some(*stored) == key && *generation == entry.preview_generation);
        let pending = entry.material_large_pending[slot];
        let failed = key.is_some_and(|key| entry.material_large_failed[slot] == Some((key, entry.preview_generation)));
        let (mut area, foot) = widgets::above_footer(ui);
        let square = area.available_size().min_elem();
        area.vertical_centered(|ui| {
            let response = widgets::picture(
                ui,
                p,
                preview.map(|(_, _, texture)| texture),
                Vec2::splat(square),
                "photo-filled",
                "",
            );
            if matches!(&entry.source, Some(Source::Material { images, .. }) if images[slot].as_ref().is_some_and(|image| image.asset.is_none())) {
                widgets::local_texture::paint(ui, p, response.rect);
            }
        });
        if preview.is_none() && key.is_some() && !pending && !failed {
            actions.push(Action::LargeMap(id, slot));
        }
        foot.show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.horizontal(|ui| {
                    if pending {
                        ui.spinner();
                    }
                    ui.label(map_label(slot));
                    if failed && let Some(error) = &entry.preview_error {
                        ui.add(egui::Label::new(egui::RichText::new(error).color(p.danger)).truncate())
                            .on_hover_text(error);
                    }
                });
            });
        });
    });
    if !open || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        imports.preview_zoom = None;
        entry.material_large_previews = std::array::from_fn(|_| None);
        entry.material_large_failed = [None; 4];
    }
}

/// Draws the loupe for one frame: whether it asked for the enlarged map.
#[cfg(test)]
pub(in crate::imports) fn loupe_asks(ctx: &egui::Context, imports: &mut Imports) -> bool {
    let theme = crate::theme::Theme::default();
    theme.apply(ctx, 1.0);
    let mut actions = Vec::new();
    crate::ui::login::test_output(ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 900.0))),
            ..Default::default()
        },
        |ui| show(ui.ctx(), &theme.palette(), imports, &mut actions),
    ));
    actions.iter().any(|action| matches!(action, Action::LargeMap(..)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_zoom_material_map_stays_while_shown_and_is_released_on_escape_and_on_close() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let image = crate::imports::tests::image(4, 4);
        let key = Uuid::new_v4();
        let mut images = Box::new(std::array::from_fn(|_| None));
        images[0] = Some(LocalImage {
            path: None,
            key,
            name: "Base".into(),
            pixels: image,
            asset: None,
            empty_alpha: false,
            from_group: false,
            stored: None,
        });
        let entry = Entry::new(
            "material.gltf".into(),
            Ok(Source::Material {
                value: Default::default(),
                images,
            }),
            Default::default(),
        );
        let id = entry.id;
        let mut imports = Imports {
            entries: vec![entry],
            ..Default::default()
        };
        imports.open_type_window(&ctx, Choice::Material);
        imports.preview_zoom = Some((id, 0));
        imports.entries[0].material_large_previews[0] = Some((
            key,
            0,
            ctx.load_texture(
                "large map",
                egui::ColorImage::filled([4, 4], egui::Color32::TRANSPARENT),
                Default::default(),
            ),
        ));
        let frame = |imports: &mut Imports, events| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show(ui.ctx(), &theme.palette(), imports, &mut actions);
                },
            );
            output.textures_delta.clear();
            actions
        };
        for _ in 0..3 {
            assert!(
                frame(&mut imports, vec![]).is_empty(),
                "the ready map needs no new large-image request"
            );
            assert_eq!(imports.preview_zoom, Some((id, 0)));
            assert!(imports.entries[0].material_large_previews[0].is_some());
        }
        frame(
            &mut imports,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(imports.open && imports.preview_zoom.is_none());
        assert!(imports.entries[0].material_large_previews[0].is_none());
        imports.preview_zoom = Some((id, 0));
        imports.entries[0].material_large_previews[0] = Some((
            key,
            0,
            ctx.load_texture(
                "reopened map",
                egui::ColorImage::filled([4, 4], egui::Color32::TRANSPARENT),
                Default::default(),
            ),
        ));
        imports.open = false;
        frame(&mut imports, vec![]);
        assert!(imports.preview_zoom.is_none());
        assert!(imports.entries[0].material_large_previews[0].is_none());
    }
}
