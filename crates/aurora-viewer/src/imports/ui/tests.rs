use super::*;

struct ImageLimitFixture {
    ctx: egui::Context,
    theme: crate::theme::Theme,
    world: crate::world::World,
    imports: Imports,
    prefs: Preferences,
    pixels: Arc<DecodedImage>,
}

impl ImageLimitFixture {
    fn new(material: bool, separate: bool) -> Self {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let pixels = crate::imports::tests::image(4096, 2048);
        let source = if material {
            Source::Material {
                value: PbrMaterial::default(),
                images: Box::new([Some(files::local_image((*pixels).clone(), "Base color".into())), None, None, None]),
            }
        } else {
            Source::Texture(pixels.clone())
        };
        let entry = Entry::new(
            if material { "large.gltf" } else { "large.png" }.into(),
            Ok(source),
            Default::default(),
        );
        let mut imports = Imports {
            open: !separate,
            active: Some(entry.id),
            entries: vec![entry],
            ..Default::default()
        };
        if separate {
            imports.open_type_window(&ctx, if material { Choice::Material } else { Choice::Texture });
        }
        Self {
            ctx,
            theme,
            world: crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load())),
            imports,
            prefs: Default::default(),
            pixels,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1440.0, 1000.0))),
                events,
                ..Default::default()
            },
            |ui| {
                show(
                    ui.ctx(),
                    &self.theme.palette(),
                    &mut self.imports,
                    &mut self.prefs,
                    &self.world,
                    &Default::default(),
                );
            },
        );
        output.textures_delta.clear();
        output
    }

    fn settle(&mut self) -> egui::FullOutput {
        for _ in 0..5 {
            self.frame(Vec::new());
        }
        self.frame(Vec::new())
    }

    fn click(&mut self, rect: egui::Rect) {
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(rect.center()),
                egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        self.settle();
    }

    fn global(&mut self, limit: bool) {
        let (rect, clip, enabled) = self
            .ctx
            .data(|data| data.get_temp::<(egui::Rect, egui::Rect, bool)>(egui::Id::unique("import_image_size_global")))
            .expect("general size control");
        assert!(enabled && clip.contains_rect(rect));
        self.click(rect);
        let choice = self
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_image_size_global_choice", limit))))
            .expect("general size choice");
        self.click(choice);
        assert_eq!(self.prefs.limit_texture_size, limit);
    }

    fn individual(&mut self, limit: ImageSizeLimit) {
        let id = self.imports.entries[0].id;
        let rect = self
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_image_size_limit", id))))
            .expect("individual size control");
        self.click(rect);
        self.assert_global_choice_label(if self.prefs.limit_texture_size { 1024 } else { 2048 });
        let choice = self
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_image_size_choice", id, limit))))
            .expect("individual size choice");
        self.click(choice);
        assert_eq!(self.imports.entries[0].image_size_limit, limit);
    }

    fn assert_global_choice_label(&mut self, maximum: u32) {
        let label = aurora_i18n::tr!("import-image-size-inherit", size = maximum);
        let output = self.frame(Vec::new());
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == label
                && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())))),
            "the inherited choice visibly names the current global limit: {label}"
        );
    }

    fn assert_upload(&self, maximum: u32, cost: i32) {
        let entry = &self.imports.entries[0];
        let options = self.imports.options(entry);
        assert_eq!((options.max_width, options.max_height), (maximum, maximum));
        assert_eq!(
            import_texture::dimensions(self.pixels.width, self.pixels.height, options),
            (maximum, maximum / 2)
        );
        let prices = Prices {
            texture: Some(10),
            large_texture: Some(50),
            ..Default::default()
        };
        let material_cost = if matches!(entry.source, Some(Source::Material { .. })) {
            prices.cost(Kind::Material, (0, 0)).expect("material fee")
        } else {
            0
        };
        assert_eq!(self.imports.total(&prices), Some(cost + material_cost));
        assert!(matches!(entry.status, Status::Ready));
        assert!(self.imports.message.is_empty());
    }
}

#[test]
fn image_size_menus_share_the_general_limit_and_keep_texture_and_material_overrides() {
    for material in [false, true] {
        for separate in [false, true] {
            let mut f = ImageLimitFixture::new(material, separate);
            f.settle();
            assert_eq!(f.imports.entries[0].image_size_limit, ImageSizeLimit::Default);
            f.assert_global_choice_label(2048);
            f.assert_upload(2048, 50);
            let generation = f.imports.entries[0].preview_generation;
            f.global(true);
            f.assert_global_choice_label(1024);
            f.assert_upload(1024, 10);
            assert!(f.imports.entries[0].preview_generation > generation);

            f.individual(ImageSizeLimit::Size2048);
            f.assert_upload(2048, 50);
            assert!(f.prefs.limit_texture_size, "an override does not replace the general choice");
            let generation = f.imports.entries[0].preview_generation;
            f.global(false);
            f.assert_upload(2048, 50);
            assert_eq!(f.imports.entries[0].preview_generation, generation);

            f.individual(ImageSizeLimit::Size1024);
            f.assert_upload(1024, 10);
            f.global(true);
            f.global(false);
            f.assert_upload(1024, 10);

            f.individual(ImageSizeLimit::Default);
            f.assert_global_choice_label(2048);
            f.assert_upload(2048, 50);
            f.global(true);
            f.assert_global_choice_label(1024);
            f.assert_upload(1024, 10);
        }
    }
}

#[test]
fn a_small_image_keeps_the_individual_size_choice_visible_without_changing_the_general_setting() {
    let mut f = ImageLimitFixture::new(false, false);
    f.prefs.limit_texture_size = true;
    f.pixels = crate::imports::tests::image(240, 180);
    f.imports.entries[0].source = Some(Source::Texture(f.pixels.clone()));
    let output = f.settle();
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("import-image-size-single"))));
    f.individual(ImageSizeLimit::Size2048);
    assert!(f.prefs.limit_texture_size);
    let entry = &f.imports.entries[0];
    assert_eq!(
        entry.source.as_ref().expect("source").dimensions(f.imports.options(entry)),
        (256, 128)
    );
}

#[test]
fn mesh_inspector_geometry_settles_without_resizing_in_a_short_work_area() {
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for window in [Choice::Bulk, Choice::Mesh] {
        for (work_width, work_height, ppp) in [
            (960.0, 520.0, 1.125),
            (1020.0, 580.0, 1.125),
            (1040.0, 600.0, 1.0),
            (901.0, 540.0, 1.125),
            (1023.5, 580.0, 1.125),
            (1040.0, 650.0, 1.0),
            (1040.0, 480.0, 1.125),
        ] {
            let screen = Vec2::new(1280.0, 800.0);
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            ctx.set_pixels_per_point(ppp);
            theme.apply(&ctx, 1.0);
            crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
            let mut draft = crate::imports::tests::mesh_fixture();
            draft.prepared = Some(Arc::new(mesh::prepare(&draft).expect("prepared fixture")));
            let entry = Entry::new("mesh.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
            let id = entry.id;
            let mut imports = Imports {
                open: true,
                choice: Choice::Mesh,
                active: Some(id),
                entries: vec![entry],
                ..Default::default()
            };
            if window == Choice::Mesh {
                imports.open = false;
                imports.open_type_window(&ctx, window);
            }
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("mesh_section", id)), 1usize));
            let mut baseline = None;
            for frame in 0..240 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
                        time: Some(frame as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| {
                        crate::ui::layout::set_work_area(
                            ui.ctx(),
                            egui::Rect::from_min_size(egui::pos2(17.333, 40.444), Vec2::new(work_width, work_height)),
                        );
                        show(
                            ui.ctx(),
                            &theme.palette(),
                            &mut imports,
                            &mut Preferences::default(),
                            &world,
                            &Default::default(),
                        );
                    },
                );
                output.textures_delta.clear();
                let size = ctx
                    .data_mut(|d| d.get_persisted::<Vec2>(egui::Id::unique(window.window_id()).with("expanded_size")))
                    .expect("mesh window size");
                let positions: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        if let egui::Shape::Text(text) = &shape.shape
                            && [
                                aurora_i18n::tr!("common-name"),
                                aurora_i18n::tr!("import-mesh"),
                                aurora_i18n::tr!("import-mesh-section-physics"),
                            ]
                            .contains(&text.galley.text())
                        {
                            Some((text.galley.text().to_owned(), text.pos))
                        } else {
                            None
                        }
                    })
                    .collect();
                if frame >= 120 {
                    let viewport = ctx
                        .data(|d| d.get_temp::<(egui::Rect, Vec2)>(egui::Id::unique(("mesh_viewport", id))))
                        .expect("mesh viewport");
                    assert!(
                        viewport.1.x <= viewport.0.width().ceil(),
                        "collision controls fit without horizontal scrolling: {viewport:?}"
                    );
                    let geometry = (size, positions, viewport);
                    let expected = baseline.get_or_insert_with(|| geometry.clone());
                    assert_eq!(
                        &geometry, expected,
                        "frame {frame}, work {work_width} × {work_height}, pixels per point {ppp}"
                    );
                }
            }
        }
    }
}

#[test]
fn settings_only_show_permissions_and_payment_and_sharing_clicks_are_per_type() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut imports = Imports {
        open: true,
        tab: Tab::Permissions,
        ..Default::default()
    };
    let mut prefs = Preferences::default();
    let frame = |imports: &mut Imports, prefs: &mut Preferences, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                show(ui.ctx(), &theme.palette(), imports, prefs, &world, &Default::default());
            },
        );
        output.textures_delta.clear();
        output
    };
    for _ in 0..8 {
        drop(frame(&mut imports, &mut prefs, Vec::new()));
    }
    let output = frame(&mut imports, &mut prefs, Vec::new());
    for label in [
        aurora_i18n::tr!("import-permissions-group"),
        aurora_i18n::tr!("import-permissions-everyone"),
        aurora_i18n::tr!("import-show-payment"),
    ] {
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text)
            if text.galley.text() == label && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())))),
            "visible Settings field: {label}"
        );
    }
    for label in [
        aurora_i18n::tr!("import-image-size-limit"),
        aurora_i18n::tr!("import-lossless"),
        aurora_i18n::tr!("import-preview-in-world"),
        aurora_i18n::tr!("import-auto-weights"),
        aurora_i18n::tr!("import-local-settings"),
        aurora_i18n::tr!("import-preview-colors"),
    ] {
        assert!(
            !output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label))
        );
    }
    for (kind, column) in [(Kind::Sound, 3usize), (Kind::Mesh, 4usize)] {
        let pos = ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_permission", kind, column))))
            .expect("permission cell")
            .center();
        for pressed in [true, false] {
            drop(frame(
                &mut imports,
                &mut prefs,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            ));
        }
    }
    assert_ne!(prefs.permissions_for(Kind::Sound).group, 0);
    assert_eq!(prefs.permissions_for(Kind::Texture).group, 0);
    assert_ne!(prefs.permissions_for(Kind::Mesh).everyone, 0);
    assert_eq!(prefs.permissions_for(Kind::Sound).everyone, 0);
    assert!(!prefs.share_group && !prefs.everyone_copy, "legacy fallbacks remain unchanged");
}

#[test]
fn mesh_palette_uses_the_shared_picker_and_applies_every_color_without_rebuilding() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let mut draft = crate::imports::tests::mesh_fixture();
    draft.preview_physics = true;
    let mut entry = Entry::new(
        "mesh.dae".into(),
        Ok(Source::Mesh(Box::new(draft))),
        Preferences::default().texture(),
    );
    entry.model = Some(Arc::new(aurora_render::preview::Model {
        parts: Vec::new(),
        center: glam::Vec3::ZERO,
        radius: 1.0,
    }));
    let id = entry.id;
    let mut imports = Imports {
        open: true,
        demo_started: true,
        choice: Choice::Mesh,
        active: Some(id),
        entries: vec![entry],
        ..Default::default()
    };
    let mut prefs = Preferences::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let frame = |imports: &mut Imports, prefs: &mut Preferences, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                show(ui.ctx(), &theme.palette(), imports, prefs, &world, &Default::default());
            },
        );
        output.textures_delta.clear();
        output
    };
    let events = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for _ in 0..6 {
        drop(frame(&mut imports, &mut prefs, Vec::new()));
    }
    let pos = ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_preview_palette", id))))
        .expect("palette button")
        .center();
    for pressed in [true, false] {
        drop(frame(&mut imports, &mut prefs, events(pos, pressed)));
    }
    for label in [
        aurora_i18n::tr!("import-preview-background"),
        aurora_i18n::tr!("import-edges"),
        aurora_i18n::tr!("import-preview-physics-fill"),
        aurora_i18n::tr!("import-preview-physics-edges"),
        aurora_i18n::tr!("import-preview-degenerate-fill"),
        aurora_i18n::tr!("import-preview-degenerate-edges"),
    ] {
        for _ in 0..4 {
            drop(frame(&mut imports, &mut prefs, Vec::new()));
        }
        let (swatch, rect) = ctx
            .data(|data| data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique(("import_preview_swatch", label))))
            .expect("shared swatch");
        for pressed in [true, false] {
            drop(frame(&mut imports, &mut prefs, events(rect.center(), pressed)));
        }
        for _ in 0..3 {
            drop(frame(&mut imports, &mut prefs, Vec::new()));
        }
        let picker = ctx
            .data(|data| data.get_temp::<widgets::color::ColorPickState>(swatch))
            .unwrap_or_else(|| panic!("common viewer picker remains open for {label}"));
        let sample = picker.field.lerp_inside(Vec2::new(0.65, 0.3));
        for pressed in [true, false] {
            drop(frame(&mut imports, &mut prefs, events(sample, pressed)));
        }
        // Close the current picker before clicking a swatch it may cover.
        let title = egui::AreaState::load(&ctx, egui::Id::unique("import_preview_colors"))
            .expect("palette window")
            .left_top_pos()
            + Vec2::new(80.0, 16.0);
        for pressed in [true, false] {
            drop(frame(&mut imports, &mut prefs, events(title, pressed)));
        }
    }
    let view = &imports.entries[0].view;
    assert_eq!(view.background, prefs.preview_background.expect("background"));
    assert_eq!(view.edge_color, prefs.preview_physics_edges.expect("physics edges"));
    assert_eq!(
        view.material.expect("physics fill").color,
        linear_color(prefs.preview_physics_fill.expect("physics color"))
    );
    assert_eq!(
        view.diagnostic_colors,
        [
            linear_color(prefs.preview_degenerate_fill.expect("diagnostic fill")),
            prefs.preview_degenerate_edges.expect("diagnostic edges")
        ]
    );
    assert!(prefs.preview_edges.is_some());
    assert_eq!(imports.entries[0].preview_generation, 0, "colors update render uniforms only");
}

#[test]
fn an_empty_batch_cannot_be_confirmed_when_local_previews_are_selected() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.balance = Some(1000);
    let source = Source::Texture(Arc::new(aurora_assets::DecodedImage {
        width: 4,
        height: 4,
        components: 4,
        discard: 0,
        data: vec![255; 64],
    }));
    let mut local = Entry::new("local.png".into(), Ok(source.clone()), Default::default());
    local.local = true;
    let mut imports = Imports {
        open: true,
        choice: Choice::Bulk,
        demo_started: true,
        entries: vec![local],
        ..Default::default()
    };
    let mut prefs = Preferences::default();
    let mut frame = |events, imports: &mut Imports| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                show(ui.ctx(), &theme.palette(), imports, &mut prefs, &world, &Default::default());
            },
        );
        output.textures_delta.clear();
        output
    };
    for has_upload in [false, true] {
        if has_upload {
            imports
                .entries
                .push(Entry::new("upload.png".into(), Ok(source.clone()), Default::default()));
        }
        for _ in 0..4 {
            drop(frame(Vec::new(), &mut imports));
        }
        drop(frame(Vec::new(), &mut imports));
        let (button, clip, enabled) = ctx
            .data(|data| data.get_temp::<(egui::Rect, egui::Rect, bool)>(egui::Id::unique("import_upload_action")))
            .expect("upload action geometry");
        assert!(clip.contains_rect(button), "upload action stays reachable: {button:?} in {clip:?}");
        assert_eq!(enabled, has_upload, "only paid upload drafts enable confirmation");
        let pos = button.center();
        for pressed in [true, false] {
            drop(frame(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut imports,
            ));
        }
        assert_eq!(
            imports.confirm,
            has_upload,
            "choice {:?}, active {:?}, busy {}, folder plan {}, pos {:?}, window {:?}",
            imports.choice,
            imports.active,
            imports.busy(),
            imports.folders.enabled,
            pos,
            ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW)))
        );
    }
}

#[test]
fn material_shape_selection_thumbnails_and_reset_work_with_real_clicks() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let pixels = aurora_assets::DecodedImage {
        width: 1,
        height: 1,
        components: 4,
        discard: 0,
        data: vec![90, 120, 160, 255],
    };
    let map = files::local_image(pixels, "map.png".into());
    let mut entry = Entry::new(
        "material.gltf".into(),
        Ok(Source::Material {
            value: PbrMaterial {
                alpha_mode: aurora_assets::AlphaMode::Mask,
                ..Default::default()
            },
            images: Box::new(std::array::from_fn(|_| Some(map.clone()))),
        }),
        Preferences::default().texture(),
    );
    entry.model = Some(Arc::new(aurora_render::preview::Model {
        parts: Vec::new(),
        center: glam::Vec3::ZERO,
        radius: 1.0,
    }));
    entry.view.yaw = 1.8;
    entry.view.pitch = -0.7;
    entry.view.distance = 6.0;
    entry.view.pan = [0.3, -0.2];
    entry.material_previews = std::array::from_fn(|slot| {
        Some((
            map.key,
            ctx.load_texture(
                format!("map_{slot}"),
                egui::ColorImage::filled([2, 1], theme.palette().teal),
                egui::TextureOptions::LINEAR,
            ),
        ))
    });
    let texture_ids = entry
        .material_previews
        .each_ref()
        .map(|preview| preview.as_ref().expect("map").1.id());
    let mut imports = Imports {
        open: true,
        choice: Choice::Material,
        active: Some(entry.id),
        entries: vec![entry],
        ..Default::default()
    };
    let mut prefs = Preferences::default();
    let mut frame = |events: Vec<egui::Event>, imports: &mut Imports| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                // Exercise the compact material layout in the shared window.
                crate::ui::layout::set_work_area(ui.ctx(), egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(820.0, 900.0)));
                show(ui.ctx(), &theme.palette(), imports, &mut prefs, &world, &Default::default());
            },
        );
        output.textures_delta.clear();
        output
    };
    let position = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape
                    && text.galley.text() == label
                {
                    Some(text.pos + text.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .expect("visible control")
    };
    let click = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for _ in 0..4 {
        drop(frame(Vec::new(), &mut imports));
    }
    let mut thumbnails_output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
            ..Default::default()
        },
        |ui| {
            let entry = &mut imports.entries[0];
            let Some(Source::Material { value, images }) = &mut entry.source else {
                panic!("material")
            };
            material_panel::maps(
                ui,
                &theme.palette(),
                entry.id,
                value,
                images,
                &mut Vec::new(),
                &entry.material_previews,
                1,
            );
        },
    );
    thumbnails_output.textures_delta.clear();
    for texture in texture_ids {
        assert!(
            thumbnails_output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::epaint::Shape::Mesh(mesh) if mesh.texture_id == texture && (mesh.calc_bounds().width() - 44.0).abs() < 0.1 && (mesh.calc_bounds().height() - 22.0).abs() < 0.1)),
            "a rectangular map keeps its aspect inside the square thumbnail"
        );
    }
    for _ in 0..3 {
        drop(frame(Vec::new(), &mut imports));
    }
    drop(frame(Vec::new(), &mut imports));
    let reset = ctx
        .data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("material_reset", imports.entries[0].id))))
        .expect("reset button")
        .center();
    for pressed in [true, false] {
        drop(frame(click(reset, pressed), &mut imports));
    }
    let view = &imports.entries[0].view;
    let default = aurora_render::preview::View::default();
    assert_eq!(
        (view.yaw, view.pitch, view.distance, view.pan),
        (default.yaw, default.pitch, default.distance, default.pan)
    );
    let output = frame(Vec::new(), &mut imports);
    let original_canvas = ctx
        .data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("material_canvas", imports.entries[0].id))))
        .expect("material canvas");
    let sphere = position(&output, aurora_i18n::tr!("import-preview-sphere"));
    for pressed in [true, false] {
        drop(frame(click(sphere, pressed), &mut imports));
    }
    let output = frame(Vec::new(), &mut imports);
    let cube = position(&output, aurora_i18n::tr!("import-preview-cube"));
    for pressed in [true, false] {
        drop(frame(click(cube, pressed), &mut imports));
    }
    assert!(imports.entries[0].material_shape == preview::MaterialShape::Cube);
    assert_eq!(imports.entries[0].preview_generation, 1);
    assert!(imports.entries[0].model.is_none());
    drop(frame(Vec::new(), &mut imports));
    let pending_canvas = ctx
        .data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("material_canvas", imports.entries[0].id))))
        .expect("pending canvas");
    assert_eq!(pending_canvas, original_canvas, "loading a new shape retains the exact canvas");
    assert_eq!(pending_canvas.size(), Vec2::splat(176.0));
    let cards = [0, 2, 3, 1].map(|slot| {
        ctx.data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("material_card", imports.entries[0].id, slot))))
            .expect("map card")
    });
    for pair in cards.windows(2) {
        assert_eq!(pair[0].left(), pair[1].left(), "one column of maps");
        assert!(pair[1].top() > pair[0].bottom());
    }
    let slots = [0, 2, 3, 1];
    let mut visible = [false; 4];
    let mut output = frame(Vec::new(), &mut imports);
    let viewport = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if slots.iter().any(|&slot| text.galley.text() == map_label(slot)) => Some(shape.clip_rect),
            _ => None,
        })
        .expect("a material map heading identifies the scroll viewport");
    // A wrapping footer leaves less room for the cards. Each heading must be
    // reachable, without assuming that all four fit at the same scroll offset.
    for step in 0..=12 {
        for (index, slot) in slots.into_iter().enumerate() {
            visible[index] |= output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.text() == map_label(slot)
                    && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())))
            });
        }
        if visible.iter().all(|&seen| seen) || step == 12 {
            break;
        }
        let pointer = slots
            .iter()
            .find_map(|&slot| {
                let card = ctx
                    .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("material_card", imports.entries[0].id, slot))))
                    .expect("map card");
                let shown = card.intersect(viewport);
                (shown.width() > 1.0 && shown.height() > 1.0).then(|| shown.center())
            })
            .expect("wheel input must target a visible part of a material map card");
        drop(frame(
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -120.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut imports,
        ));
        for _ in 0..60 {
            drop(frame(Vec::new(), &mut imports));
        }
        output = frame(Vec::new(), &mut imports);
    }
    let missing: Vec<_> = slots
        .into_iter()
        .zip(visible)
        .filter(|(_, seen)| !*seen)
        .map(|(slot, _)| map_label(slot))
        .collect();
    assert!(
        missing.is_empty(),
        "material map headings remain unreachable after bounded scrolling: {missing:?}; viewport: {viewport:?}"
    );
}

#[test]
fn sound_split_and_amplification_controls_fit_inside_the_first_opened_window() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut entry = Entry::new(
        "Track.wav".into(),
        Ok(Source::Sound(Arc::new(Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.8; 44100 * 6],
        }))),
        Default::default(),
    );
    entry.sound.options = sound::Options {
        gain: 0.5,
        start: 0.25,
        end: Some(5.5),
        segment: Some(2.0),
        ..Default::default()
    };
    let mut imports = Imports {
        open: true,
        choice: Choice::Sound,
        active: Some(entry.id),
        entries: vec![entry],
        ..Default::default()
    };
    let mut prefs = Preferences::default();
    let mut frame = || {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show(ui.ctx(), &theme.palette(), &mut imports, &mut prefs, &world, &Default::default());
            },
        );
        output.textures_delta.clear();
        output
    };
    for _ in 0..60 {
        drop(frame());
    }
    let output = frame();
    for label in [
        aurora_i18n::tr!("import-sound-volume"),
        aurora_i18n::tr!("import-sound-split"),
        aurora_i18n::tr!("import-sound-clipping"),
    ] {
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text)
            if text.galley.text() == label && shape.clip_rect.contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())))),
            "sound control must be visible without scrolling: {label}"
        );
    }
}

#[test]
fn import_footer_distinguishes_connection_mesh_access_quotes_and_missing_prices() {
    let account = Uuid::from_u128(40);
    let mut mesh_entry = Entry::new(
        "mesh.dae".into(),
        Ok(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture()))),
        Default::default(),
    );
    let request = Uuid::new_v4();
    let Some(Source::Mesh(draft)) = &mut mesh_entry.source else {
        panic!("mesh")
    };
    draft.pending = Some((request, 0));
    let texture = Entry::new(
        "image.png".into(),
        Ok(Source::Texture(Arc::new(DecodedImage {
            width: 1,
            height: 1,
            components: 3,
            data: vec![255; 3],
            discard: 0,
        }))),
        Default::default(),
    );
    let mut imports = Imports {
        choice: Choice::Bulk,
        entries: vec![mesh_entry, texture],
        mesh_permission_account: account,
        ..Default::default()
    };
    let prices = Prices {
        texture: Some(10),
        ..Default::default()
    };
    assert_eq!(
        price_label(&imports, &prices, false, account),
        aurora_i18n::tr!("import-price-unavailable")
    );
    assert_eq!(
        price_label(&imports, &prices, true, account),
        aurora_i18n::tr!("import-mesh-fee-required")
    );
    imports.mesh_quoted(request, Err(Error::MeshPermission));
    assert!(mesh_blocked(&imports, true, account));
    assert_eq!(
        price_label(&imports, &prices, true, account),
        aurora_i18n::tr!("import-mesh-account-denied")
    );
    assert!(
        !mesh_blocked(&imports, true, Uuid::from_u128(41)),
        "another account does not inherit a previous refusal"
    );
    imports.entries[0].selected = false;
    assert!(
        !mesh_blocked(&imports, true, account),
        "an unselected mesh cannot block texture imports"
    );
    assert_eq!(
        price_label(&imports, &prices, true, account),
        aurora_i18n::tr!("import-total", cost = 10)
    );
    assert_eq!(
        price_label(&imports, &Prices::default(), true, account),
        aurora_i18n::tr!("import-price-pending")
    );
    imports.entries[1].status = Status::Error("bad pixels".into());
    assert_eq!(
        price_label(&imports, &prices, true, account),
        aurora_i18n::tr!("import-fix-errors-before-upload")
    );
}

#[test]
fn mixed_batch_exposes_the_mesh_fee_button() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut draft = crate::imports::tests::mesh_fixture();
    draft.prepared = Some(Arc::new(mesh::prepare(&draft).expect("ready mesh")));
    let entry = Entry::new("mesh.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        open: true,
        choice: Choice::Bulk,
        active: Some(id),
        entries: vec![entry],
        ..Default::default()
    };
    let mut prefs = Preferences::default();
    let mut frame = |events| {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                actions = show(ui.ctx(), &theme.palette(), &mut imports, &mut prefs, &world, &Default::default());
            },
        );
        output.textures_delta.clear();
        (output, actions)
    };
    for _ in 0..4 {
        drop(frame(Vec::new()));
    }
    let (output, _) = frame(Vec::new());
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| {
            if let egui::epaint::Shape::Text(text) = &shape.shape
                && text.galley.text() == aurora_i18n::tr!("import-calculate-fee")
            {
                Some(text.pos + text.galley.size() * 0.5)
            } else {
                None
            }
        })
        .expect("mesh fee button visible in batch mode");
    let (_, actions) = frame(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert!(matches!(actions.as_slice(), [Action::Quote(entry)] if *entry == id));
}

#[test]
fn mesh_physics_warning_keeps_analyze_and_repair_visible_in_the_full_window() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut draft = crate::imports::tests::invalid_physics_fixture();
    draft.prepared = Some(Arc::new(mesh::prepare(&draft).expect("validated physics")));
    let entry = Entry::new("physics.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        open: true,
        demo_started: true,
        choice: Choice::Mesh,
        active: Some(id),
        entries: vec![entry],
        ..Default::default()
    };
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(("mesh_section", id)), 1usize));
    for _ in 0..4 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show(
                    ui.ctx(),
                    &theme.palette(),
                    &mut imports,
                    &mut Preferences::default(),
                    &world,
                    &Default::default(),
                );
            },
        );
        output.textures_delta.clear();
    }
    for key in ["import_physics_analyze_action", "import_mesh_repair_action"] {
        let (rect, clip) = ctx
            .data(|data| data.get_temp::<(egui::Rect, egui::Rect)>(egui::Id::unique(key)))
            .expect("visible physics action");
        assert!(
            rect.height() >= 20.0 && clip.contains_rect(rect),
            "{key} must remain visible and clickable"
        );
    }
}

#[test]
fn every_local_asset_exposes_the_same_three_actions_without_a_footer_close_button() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut prefs = Preferences::default();
    let sources = [
        Source::Texture(Arc::new(DecodedImage {
            width: 1,
            height: 1,
            components: 3,
            data: vec![255; 3],
            discard: 0,
        })),
        Source::Material {
            value: PbrMaterial::default(),
            images: Box::new(std::array::from_fn(|_| None)),
        },
        Source::Mesh(Box::new(crate::imports::tests::mesh_fixture())),
    ];
    for source in sources {
        let mut entry = Entry::new("preview".into(), Ok(source), Default::default());
        entry.local = true;
        let id = entry.id;
        let mut imports = Imports {
            open: true,
            choice: Choice::Local,
            entries: vec![entry],
            active: Some(id),
            ..Default::default()
        };
        let mut frame = |events| {
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| actions = show(ui.ctx(), &theme.palette(), &mut imports, &mut prefs, &world, &Default::default()),
            );
            output.textures_delta.clear();
            (output, actions)
        };
        for _ in 0..3 {
            drop(frame(Vec::new()));
        }
        let (output, _) = frame(Vec::new());
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos + text.galley.size() * 0.5)),
                _ => None,
            })
            .collect();
        assert!(!texts.iter().any(|(text, _)| text == aurora_i18n::tr!("common-close")));
        for (index, label) in [
            aurora_i18n::tr!("import-local-apply"),
            aurora_i18n::tr!("import-local-clear"),
            aurora_i18n::tr!("import-local-rez"),
        ]
        .into_iter()
        .enumerate()
        {
            let (current, _) = frame(Vec::new());
            let pos = current
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) if text.galley.text() == label => Some(text.pos + text.galley.size() * 0.5),
                    _ => None,
                })
                .expect("local control visible");
            for pressed in [true, false] {
                let (_, actions) = frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                if !pressed {
                    assert!(
                        match actions.as_slice() {
                            [Action::Local(entry)] => index == 0 && *entry == id,
                            [Action::ClearLocal(entry)] => index == 1 && *entry == id,
                            [Action::RezLocal(entry)] => index == 2 && *entry == id,
                            _ => false,
                        },
                        "local button dispatches its action"
                    );
                }
            }
        }
    }
}

#[test]
fn mesh_error_details_are_explained_and_uncertain_transfers_keep_the_inventory_warning() {
    let rejection = aurora_net::inventory::upload::Rejection {
        status: Some(400),
        identifier: "MAV_FOUND_DEGENERATE_TRIANGLES".into(),
        messages: vec!["MAV_FOUND_DEGENERATE_TRIANGLES".into()],
    };
    let refused = error(Error::Refused(rejection.clone()));
    assert!(refused.contains("400"));
    assert!(refused.contains(&rejection.identifier));
    let explanation = aurora_i18n::tr!("import-mesh-error-degenerate");
    assert_eq!(refused.matches(explanation).count(), 1, "validation reason explained once");
    let uncertain = error(Error::Uncertain(rejection));
    assert!(uncertain.starts_with(aurora_i18n::tr!("import-unknown-outcome")));
    assert!(uncertain.contains(explanation));
    let missing = error(Error::Refused(aurora_net::inventory::upload::Rejection {
        status: Some(403),
        identifier: String::new(),
        messages: Vec::new(),
    }));
    assert!(missing.contains(aurora_i18n::tr!("import-error-no-details")));
}

#[test]
fn clicking_an_animation_selects_and_restarts_its_preview() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut prefs = Preferences {
        preview_on_avatar: true,
        ..Default::default()
    };
    let mut imports = Imports {
        open: true,
        choice: Choice::Animation,
        ..Default::default()
    };
    let animation = Arc::new(Animation {
        base_priority: 2,
        duration: 2.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 2.0,
        looping: false,
        ends_after: None,
        ease_in: 0.3,
        ease_out: 0.3,
        hand_pose: 0,
        joints: Vec::new(),
    });
    for name in ["first", "second"] {
        let mut entry = Entry::new(
            PathBuf::from(format!("{name}.anim")),
            Ok(Source::Animation {
                bytes: Arc::new(Vec::new()),
                animation: animation.clone(),
                bvh: None,
            }),
            prefs.texture(),
        );
        entry.player.started = true;
        entry.player.position = 2.0;
        imports.entries.push(entry);
    }
    imports.active = Some(imports.entries[0].id);
    let target = imports.entries[1].id;
    let mut position = None;
    let mut frame = |events: Vec<egui::Event>, imports: &mut Imports| {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                actions = show(
                    ui.ctx(),
                    &theme.palette(),
                    imports,
                    &mut prefs,
                    &world,
                    &crate::ui::inventory::InventoryPreferences::default(),
                );
            },
        );
        output.textures_delta.clear();
        (output, actions)
    };
    for frame_index in 0..3 {
        let (output, actions) = frame(Vec::new(), &mut imports);
        assert!(actions.is_empty());
        if frame_index == 2 {
            let active = imports.active.expect("active animation");
            let rect = |key: &str| {
                ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique((key, active))))
                    .expect(key)
            };
            let (canvas, play, in_world) = (
                rect("animation_canvas"),
                rect("import_animation_play"),
                rect("import_animation_in_world"),
            );
            assert!(canvas.contains_rect(play), "the player lies over the stage's foot");
            assert!(
                (in_world.center().y - play.center().y).abs() < 1.0 && in_world.left() > play.right(),
                "Preview in-world shares the player's row"
            );
        }
        position = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == "second" => Some(text.pos + text.galley.size() * 0.5),
                _ => None,
            })
            .or(position);
    }
    let pos = position.expect("second animation row visible");
    // Both switching to a finished preview and clicking its selected row replay it.
    for _ in 0..2 {
        let mut actions = Vec::new();
        for pressed in [true, false] {
            let (output, next) = frame(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut imports,
            );
            drop(output);
            actions.extend(next);
        }
        assert_eq!(imports.active, Some(target));
        assert!(matches!(actions.as_slice(), [Action::Play(id, true)] if *id == target));
    }
    drop(frame);
    assert!(prefs.preview_on_avatar, "selecting another animation keeps the common preference");
}

/// The loop's ends are dragged on the player (human pick, 2026-12-05): the
/// start follows the pointer, snapped to the BVH's frames, and the header
/// keeps it.
#[test]
fn the_loop_start_drags_on_the_player_and_snaps_to_frames() {
    use super::animation_controls::Handle;
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut prefs = Preferences::default();
    let mut imports = Imports {
        open: true,
        choice: Choice::Animation,
        ..Default::default()
    };
    let animation = Arc::new(Animation {
        base_priority: 2,
        duration: 2.0,
        emote_name: String::new(),
        loop_in: 0.5,
        loop_out: 1.5,
        looping: true,
        ends_after: None,
        ease_in: 0.3,
        ease_out: 0.3,
        hand_pose: 0,
        joints: Vec::new(),
    });
    imports.entries.push(Entry::new(
        PathBuf::from("loop.bvh"),
        Ok(Source::Animation {
            bytes: Arc::new(Vec::new()),
            animation,
            bvh: Some(BvhInfo {
                frames: 21,
                frame_time: 0.1,
            }),
        }),
        prefs.texture(),
    ));
    let id = imports.entries[0].id;
    imports.active = Some(id);
    let mut frame = |events: Vec<egui::Event>, imports: &mut Imports| {
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                show(
                    ui.ctx(),
                    &theme.palette(),
                    imports,
                    &mut prefs,
                    &world,
                    &crate::ui::inventory::InventoryPreferences::default(),
                );
            },
        );
        crate::ui::login::test_output(output);
    };
    for _ in 0..3 {
        frame(Vec::new(), &mut imports);
    }
    let rect = |handle: Handle| {
        ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_animation_handle", id, handle))))
            .expect("handle drawn")
    };
    let (start, ease_in, ease_out) = (rect(Handle::LoopIn), rect(Handle::EaseIn), rect(Handle::EaseOut));
    // the ramps' diamonds sit at 0.3 s and 1.7 s: the scale of the track
    let per_second = (ease_out.center().x - ease_in.center().x) / 1.4;
    let from = start.center();
    let to = from + Vec2::new(0.43 * per_second, 0.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![egui::Event::PointerMoved(from), button(from, true)], &mut imports);
    frame(vec![egui::Event::PointerMoved(from + Vec2::new(6.0, 0.0))], &mut imports);
    frame(vec![egui::Event::PointerMoved(to)], &mut imports);
    frame(vec![button(to, false)], &mut imports);
    frame(Vec::new(), &mut imports);
    let Some(Source::Animation { animation, .. }) = &imports.entries[0].source else {
        panic!("an animation")
    };
    assert!((animation.loop_in - 0.9).abs() < 1e-4, "snapped to frame 9: {}", animation.loop_in);
    assert!((animation.loop_out - 1.5).abs() < 1e-4, "the end stays");
}

/// The preview model's menu: our own avatar by default; Standard, a saved
/// model or Add model turn it off, each through its action, without playing
/// or uploading anything.
#[test]
fn the_preview_model_menu_offers_our_avatar_first_then_standard_and_add_model() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let id = Uuid::new_v4();
    let mut prefs = Preferences::default();
    assert!(prefs.animation_own_avatar, "our own avatar is the default model");
    let model = super::super::animation_model::Selection::default();
    let frame = |events, prefs: &mut Preferences| {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 500.0))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(330.0);
                animation_controls::model_menu(ui, &theme.palette(), id, prefs, &model, true, false, &mut actions);
            },
        );
        output.textures_delta.clear();
        (output, actions)
    };
    let click = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for _ in 0..3 {
        drop(frame(Vec::new(), &mut prefs));
    }
    let pill = ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("animation_model_menu", id))))
        .expect("model menu");
    let open_and_pick = |label: &str, prefs: &mut Preferences| {
        for pressed in [true, false] {
            drop(frame(click(pill.center(), pressed), prefs));
        }
        let (output, _) = frame(Vec::new(), prefs);
        let names: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos + text.galley.size() * 0.5)),
                _ => None,
            })
            .collect();
        drop(output);
        let at = names
            .iter()
            .filter(|(text, at)| text == label && !pill.contains(*at))
            .map(|(_, at)| *at)
            .next()
            .unwrap_or_else(|| panic!("{label} in the menu: {names:?}"));
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(frame(click(at, pressed), prefs).1);
        }
        actions
    };
    let standard = open_and_pick(aurora_i18n::tr!("import-animation-model-default"), &mut prefs);
    assert!(standard.is_empty(), "Standard is already loaded: nothing to restore");
    assert!(!prefs.animation_own_avatar);
    let own = open_and_pick(aurora_i18n::tr!("import-animation-model-own"), &mut prefs);
    assert!(own.is_empty() && prefs.animation_own_avatar, "our avatar needs no file");
    let add = open_and_pick(aurora_i18n::tr!("import-animation-model-choose"), &mut prefs);
    assert!(matches!(add.as_slice(), [Action::AnimationModel(target)] if *target == id));
    assert!(!prefs.animation_own_avatar, "the added model is shown once it loads");
}

#[test]
fn popup_rows_keep_their_rectangles_when_hover_changes() {
    let ctx = egui::Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let mut selected = 0;
    let mut rectangles: Vec<egui::Rect> = Vec::new();
    for hover in [None, Some(0), Some(1), Some(2), None] {
        for _ in 0..3 {
            let pointer = hover.map(|index| rectangles[index].center());
            let mut current = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 500.0))),
                    events: pointer.map_or_else(Vec::new, |pos| vec![egui::Event::PointerMoved(pos)]),
                    ..Default::default()
                },
                |ui| {
                    egui::containers::menu::menu_style(ui.style_mut());
                    ui.set_width(250.0);
                    for (index, label) in ["Convex hull only", "Medium", "Bounding box"].into_iter().enumerate() {
                        current.push(selection(ui, &mut selected, index, label).rect);
                    }
                },
            );
            output.textures_delta.clear();
            drop(output);
            if !rectangles.is_empty() {
                assert_eq!(current, rectangles);
            }
            rectangles = current;
        }
    }
    assert_eq!(selected, 0);
}

#[test]
fn the_saved_animation_models_are_picked_or_removed_from_the_menu() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let id = Uuid::new_v4();
    let saved = vec![
        super::super::animation_model::Saved {
            id: Uuid::new_v4(),
            name: "Tail fixture with a long name".into(),
            path: "tail.dae".into(),
        },
        super::super::animation_model::Saved {
            id: Uuid::new_v4(),
            name: "Wing fixture".into(),
            path: "wings.glb".into(),
        },
    ];
    let mut prefs = Preferences {
        animation_models: saved.clone(),
        ..Default::default()
    };
    let mut model = super::super::animation_model::Selection::default();
    let frame = |events, prefs: &mut Preferences, model: &super::super::animation_model::Selection| {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 500.0))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(330.0);
                animation_controls::model_menu(ui, &theme.palette(), id, prefs, model, true, false, &mut actions);
            },
        );
        output.textures_delta.clear();
        (output, actions)
    };
    let click = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for _ in 0..3 {
        drop(frame(Vec::new(), &mut prefs, &model));
    }
    let pill = ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("animation_model_menu", id))))
        .expect("model menu");
    for pressed in [true, false] {
        drop(frame(click(pill.center(), pressed), &mut prefs, &model));
    }
    let (output, _) = frame(Vec::new(), &mut prefs, &model);
    let wing = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Wing fixture" => Some(text.pos + text.galley.size() * 0.5),
            _ => None,
        })
        .expect("saved model in the menu");
    drop(output);
    let mut actions = Vec::new();
    for pressed in [true, false] {
        actions.extend(frame(click(wing, pressed), &mut prefs, &model).1);
    }
    assert!(matches!(actions.as_slice(), [Action::SelectAnimationModel(target, selected)] if *target == id && *selected == saved[1].id));
    assert!(!prefs.animation_own_avatar, "a saved model takes our avatar's place");
    model.saved = Some(saved[1].id);
    drop(frame(Vec::new(), &mut prefs, &model));
    for pressed in [true, false] {
        drop(frame(click(pill.center(), pressed), &mut prefs, &model));
    }
    drop(frame(Vec::new(), &mut prefs, &model));
    let remove = |saved: Uuid| {
        ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("animation_model_remove", id, saved))))
            .expect("removal button")
    };
    let (remove_tail, remove_wing) = (remove(saved[0].id), remove(saved[1].id));
    assert!(
        (remove_tail.right() - remove_wing.right()).abs() < 0.1,
        "the removal buttons align whatever the name's length"
    );
    let mut actions = Vec::new();
    for pressed in [true, false] {
        actions.extend(frame(click(remove_tail.center(), pressed), &mut prefs, &model).1);
    }
    assert!(matches!(actions.as_slice(), [Action::RemoveAnimationModel(removed)] if *removed == saved[0].id));
    assert_eq!(model.saved, Some(saved[1].id), "removing another row does not select it");
    let (output, _) = frame(Vec::new(), &mut prefs, &model);
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Wing fixture")),
        "the menu stays open after a removal"
    );
}

/// The enlarged preview keeps its size, its camera hint wrapped in a narrow
/// window.
#[test]
fn the_enlarged_preview_keeps_its_size() {
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    crate::ui::widgets::steady_tests::assert_window_steady(
        "import_large_preview",
        &[Vec2::new(760.0, 590.0), Vec2::new(420.0, 360.0)],
        aurora_i18n::tr!("import-preview-reset-view"),
        || {
            let draft = crate::imports::tests::mesh_fixture();
            let entry = Entry::new("mesh.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
            Imports {
                open: true,
                preview_zoom: Some((entry.id, None)),
                entries: vec![entry],
                ..Default::default()
            }
        },
        |imports, ctx, p| {
            show(ctx, p, imports, &mut Preferences::default(), &world, &Default::default());
        },
    );
}
