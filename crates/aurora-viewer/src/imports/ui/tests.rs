use super::*;

#[test]
fn the_import_window_settles_without_resizing_in_a_short_work_area() {
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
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
        let work = egui::Rect::from_min_size(egui::pos2(17.333, 40.444), Vec2::new(work_width, work_height));
        let mut baseline = None;
        for frame in 0..140 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    crate::ui::layout::set_work_area(ui.ctx(), work);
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
            if frame >= 120 {
                let window = ctx
                    .memory(|memory| memory.area_rect(egui::Id::unique(WINDOW)))
                    .expect("import window");
                assert!(
                    window.width() <= work.width() + 1.0 && window.height() <= work.height() + 1.0,
                    "the window fits the work area: {window:?} in {work:?}"
                );
                let expected = baseline.get_or_insert(window);
                assert_eq!(
                    window, *expected,
                    "frame {frame}, work {work_width} × {work_height}, pixels per point {ppp}"
                );
            }
        }
    }
}

#[test]
fn sharing_clicks_on_the_options_page_are_per_type() {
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
    drop(frame(&mut imports, &mut prefs, Vec::new()));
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
    draft.pending = Some(request);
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
fn mixed_batch_exposes_the_mesh_fee_button_for_meshes_never_opened_too() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut draft = crate::imports::tests::mesh_fixture();
    draft.prepared = Some(Arc::new(mesh::prepare(&draft).expect("ready mesh")));
    let entry = Entry::new("mesh.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    // a second mesh never selected: its shape not made yet, the price
    // request makes it on its worker (`Imports::quote_mesh`)
    let other = Entry::new(
        "other.dae".into(),
        Ok(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture()))),
        Default::default(),
    );
    let other_id = other.id;
    // the price is asked only while signed in (or in the demo)
    let mut imports = Imports {
        open: true,
        choice: Choice::Bulk,
        active: Some(id),
        entries: vec![entry, other],
        demo_started: true,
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
                && text.galley.text() == aurora_i18n::tr!("import-calculate-price")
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
    let quoted: Vec<_> = actions
        .iter()
        .filter_map(|action| match action {
            Action::Quote(entry) => Some(*entry),
            _ => None,
        })
        .collect();
    assert_eq!(quoted, vec![id, other_id]);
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
            bvh: Some(BvhInfo { frame_time: 0.1 }),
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
    assert!(
        prefs.animation_own_avatar,
        "our avatar stays until the window opens the dialog, and comes back if it is cancelled"
    );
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

/// The enlarged map keeps its size, its label under it in a narrow window.
#[test]
fn the_enlarged_preview_keeps_its_size() {
    crate::ui::widgets::steady_tests::assert_window_steady(
        "import_large_preview",
        &[Vec2::new(760.0, 590.0), Vec2::new(420.0, 360.0)],
        map_label(0),
        || {
            let material = Source::Material {
                value: PbrMaterial::default(),
                images: Box::new([
                    Some(files::local_image(
                        (*crate::imports::tests::image(4, 4)).clone(),
                        "Base color".into(),
                    )),
                    None,
                    None,
                    None,
                ]),
            };
            let entry = Entry::new("material.gltf".into(), Ok(material), Default::default());
            Imports {
                open: true,
                preview_zoom: Some((entry.id, 0)),
                entries: vec![entry],
                ..Default::default()
            }
        },
        // the loupe alone: the import window's material card names the
        // same map
        |imports, ctx, p| {
            zoom::show(ctx, p, imports, &mut Vec::new());
        },
    );
}

/// The palette button closing the preview's colours forgets that they were
/// outside; opening them does not.
#[test]
fn the_preview_colours_closed_by_their_button_open_inside_the_next_time() {
    let mut frames = widgets::elide_tests::Frames::new();
    let theme = crate::theme::Theme::default();
    theme.apply(&frames.ctx, 1.0);
    let p = theme.palette();
    let ctx = frames.ctx.clone();
    let entry = Uuid::from_u128(6985);
    let mut prefs = Preferences::default();
    let id = egui::Id::unique("import_preview_colors");
    crate::outside::want(&ctx, id, true);
    let mut draw = |ui: &mut egui::Ui| preview_colors_button(ui, &p, entry, &mut prefs);
    for _ in 0..3 {
        frames.run(Vec::new(), &mut draw);
    }
    let button = ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_preview_palette", entry))))
        .expect("the palette button")
        .center();
    let open = || ctx.data(|data| data.get_temp::<bool>(egui::Id::unique(("import_preview_colors_open", entry))));
    frames.click(button, &mut draw);
    frames.run(Vec::new(), &mut draw);
    assert_eq!(open(), Some(true));
    assert!(crate::outside::wanted(&ctx, id));
    frames.click(button, &mut draw);
    assert_eq!(open(), Some(false));
    assert!(!crate::outside::wanted(&ctx, id));
}

#[test]
fn a_long_list_of_the_import_window_opens_on_its_current_choice() {
    use crate::ui::widgets::choice_tests::{assert_opens_on, opened};
    let mut current = 17;
    let texts = opened("instance 17", |ui| {
        egui::ComboBox::from_id_salt("instances")
            .selected_text(format!("instance {current}"))
            .show_choices(ui, |ui| {
                for index in 0..20 {
                    list_selection(ui, &mut current, index, format!("instance {index}"));
                }
            });
    });
    assert_opens_on(&texts, "instance 17", "instance 0");
    assert_eq!(current, 17);
}
